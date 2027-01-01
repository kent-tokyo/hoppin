//! Running the steps of one thread.

use super::*;
use std::path::Path;

/// A transform step run inside a segment.
pub(super) struct Unit {
    pub(super) step: StepDef,
    pub(super) t: Option<Box<dyn Transform + Send>>,
    /// Columns the step receives (for error rows).
    pub(super) width: usize,
    pub(super) input_schema: Schema,
    pub(super) rep: StepReport,
}

/// An output at the end of a segment, opened on the segment's thread.
pub(super) struct OutputSpec {
    pub(super) step: StepDef,
    pub(super) endpoint: Endpoint,
    pub(super) schema: Schema,
    pub(super) pipeline: String,
    /// Another step of the pipeline may write the same table.
    pub(super) shares_table: bool,
}

// One per segment, made once per run: the size does not matter.
#[allow(clippy::large_enum_variant)]
pub(super) enum Tail {
    Outs(Outs),
    Output(OutputSpec),
}

/// Steps that run on one thread: rows from an input or a queue, through a
/// run of transforms with one way in and one way out each, to the next
/// steps' queues or to an output. A plain chain is one segment, so it
/// pays nothing for the graph.
pub(super) struct Segment {
    pub(super) units: Vec<Unit>,
    pub(super) tail: Tail,
    pub(super) shared: Shared,
}

/// Where a segment's rows end up.
pub(super) enum Sink {
    Outs(Outs),
    File {
        sink: Box<dyn FileOut>,
        rep: StepReport,
        step: String,
    },
    Db {
        w: Option<DbWriter>,
        rep: StepReport,
    },
}

impl Sink {
    pub(super) fn has_false(&self) -> bool {
        matches!(self, Sink::Outs(o) if !o.falses.is_empty())
    }

    pub(super) fn deliver(&mut self, row: Row, shared: &Shared) -> Result<(), Fail> {
        match self {
            Sink::Outs(o) => o.send(row),
            Sink::File { sink, rep, step } => {
                rep.rows_in += 1;
                match timed(&mut rep.processing_ns, || sink.write_owned(row))? {
                    None => rep.rows_out += 1,
                    Some((row, reason)) => {
                        rep.reject(None, &reason);
                        shared.reject(
                            step,
                            Rejected {
                                location: Location::file(step.as_str()).with_row(row.row),
                                reason,
                                raw: row.values.iter().map(ToString::to_string).collect(),
                            },
                        );
                    }
                }
                Ok(())
            }
            Sink::Db { w, rep } => {
                rep.rows_in += 1;
                let writer = w.as_mut().expect("open until the end");
                if timed(&mut rep.processing_ns, || writer.write(row)).is_err() {
                    let failed = w.take().expect("open");
                    return Err(Fail::Real(failed.failure()));
                }
                rep.rows_out += 1;
                Ok(())
            }
        }
    }
}

impl Segment {
    /// Runs one row through the transforms and on to the sink.
    pub(super) fn push(&mut self, row: Row, sink: &mut Sink) -> Result<(), Fail> {
        push_through(&mut self.units, &self.shared, row, sink)
    }

    /// A row for the second input of the first step (a join or lookup).
    pub(super) fn push_second(&mut self, row: Row) -> Result<(), Fail> {
        let u = &mut self.units[0];
        u.rep.rows_in += 1;
        timed(&mut u.rep.processing_ns, || {
            u.t.as_mut().expect("a join or lookup").apply_second(row)
        })?;
        Ok(())
    }

    /// The second input of the first step ended: the rows it held back go
    /// on through the steps after it.
    pub(super) fn second_done(&mut self, sink: &mut Sink) -> Result<(), Fail> {
        let (head, tail) = self.units.split_at_mut(1);
        let u = &mut head[0];
        let t = u.t.as_mut().expect("a join or lookup");
        let mut rows = timed(&mut u.rep.processing_ns, || t.second_done())?;
        while let Some(row) = timed(&mut u.rep.processing_ns, || rows.next()) {
            u.rep.rows_out += 1;
            push_through(tail, &self.shared, row?, sink)?;
            self.shared.check()?;
        }
        Ok(())
    }

    /// After the last row: the rows sorts and aggregates held back, each
    /// through the steps after it.
    pub(super) fn drain(&mut self, sink: &mut Sink) -> Result<(), Fail> {
        for k in 0..self.units.len() {
            let (head, tail) = self.units.split_at_mut(k + 1);
            let u = &mut head[k];
            let Some(t) = u.t.as_mut() else { continue };
            let mut rows = timed(&mut u.rep.processing_ns, || t.finish())?;
            while let Some(row) = timed(&mut u.rep.processing_ns, || rows.next()) {
                u.rep.rows_out += 1;
                push_through(tail, &self.shared, row?, sink)?;
                self.shared.check()?;
            }
        }
        Ok(())
    }

    /// Opens the tail: the next steps' queues or the output.
    pub(super) fn open(&mut self) -> Result<Sink, Fail> {
        let tail = std::mem::replace(&mut self.tail, Tail::Outs(Outs::default()));
        let spec = match tail {
            Tail::Outs(o) => return Ok(Sink::Outs(o)),
            Tail::Output(spec) => spec,
        };
        let step = &spec.step;
        let real = |e: String| Fail::Real(format!("step `{}`: {e}", step.name));
        let rep = step_report(step);
        if let Some(c) = &self.shared.bounded_capture
            && c.step == step.name
        {
            let mut sink: Box<dyn FileOut> = Box::new(BoundedOut(c.clone()));
            sink.begin(&spec.schema)?;
            return Ok(Sink::File {
                sink,
                rep,
                step: step.name.clone(),
            });
        }
        if let Some(c) = &self.shared.capture
            && (c.step == step.name || c.durable_outputs.contains_key(&step.name))
        {
            let path = c
                .durable_outputs
                .get(&step.name)
                .or(c.durable_path.as_ref());
            let mut sink: Box<dyn FileOut> = if let Some(path) = path {
                let writer = crate::spill::DurableRowsWriter::create(path, &spec.schema)
                    .map_err(|error| real(format!("cannot create {}: {error}", path.display())))?;
                Box::new(DurableOut {
                    capture: c.clone(),
                    writer: Some(writer),
                })
            } else {
                Box::new(MemOut(c.clone(), Vec::new()))
            };
            sink.begin(&spec.schema)?;
            return Ok(Sink::File {
                sink,
                rep,
                step: step.name.clone(),
            });
        }
        if let StepKind::DbOutput {
            sum_columns,
            url,
            table,
            truncate,
            min_rows,
            work_table,
            mode,
            keys,
            update,
            replace_by,
            stage,
            stage_url,
        } = &step.kind
        {
            let how = crate::db_step::Write {
                sum_columns: sum_columns.clone(),
                truncate: *truncate,
                min_rows: *min_rows,
                work_table: work_table.clone(),
                mode: *mode,
                keys: keys.clone(),
                update: update.clone(),
                replace_by: replace_by.clone(),
                skip_unchanged: false,
                stage: stage.clone(),
                stage_url: stage_url.clone(),
                unlocked: spec.shares_table,
            };
            let mut w = DbWriter::start(url, table, how, &spec.pipeline);
            if w.begin(&spec.schema).is_err() {
                return Err(real(w.failure()));
            }
            return Ok(Sink::Db { w: Some(w), rep });
        }
        if let StepKind::ClickHouseOutput(c) = &step.kind {
            let mut sink: Box<dyn FileOut> = Box::new(super::outputs::ClickHouseOut(
                crate::clickhouse::Output::new(&step.name, (**c).clone()),
            ));
            sink.begin(&spec.schema)?;
            return Ok(Sink::File {
                sink,
                rep,
                step: step.name.clone(),
            });
        }
        if let StepKind::FirebirdOutput(c) = &step.kind {
            let mut sink: Box<dyn FileOut> = Box::new(super::outputs::FirebirdOut(
                crate::firebird::Output::new(&step.name, (**c).clone()),
            ));
            sink.begin(&spec.schema)?;
            return Ok(Sink::File {
                sink,
                rep,
                step: step.name.clone(),
            });
        }
        if let StepKind::CassandraOutput(c) = &step.kind {
            let mut sink: Box<dyn FileOut> = Box::new(super::outputs::CassandraOut(
                crate::cassandra::Output::new(&step.name, (**c).clone()),
            ));
            sink.begin(&spec.schema)?;
            return Ok(Sink::File {
                sink,
                rep,
                step: step.name.clone(),
            });
        }
        if let StepKind::DynamoOutput(c) = &step.kind {
            let mut sink: Box<dyn FileOut> = Box::new(super::outputs::DynamoOut(
                crate::dynamodb::Output::new(&step.name, (**c).clone()),
            ));
            sink.begin(&spec.schema)?;
            return Ok(Sink::File {
                sink,
                rep,
                step: step.name.clone(),
            });
        }
        if let StepKind::ElasticOutput(e) = &step.kind {
            let mut sink: Box<dyn FileOut> = Box::new(super::outputs::ElasticOut(
                crate::elasticsearch::Output::new(&step.name, (**e).clone()),
            ));
            sink.begin(&spec.schema)?;
            return Ok(Sink::File {
                sink,
                rep,
                step: step.name.clone(),
            });
        }
        let path = spec.endpoint.path().expect("a file output").to_path_buf();
        let split = matches!(
            step.kind,
            StepKind::CsvOutput {
                file_column: Some(_),
                ..
            }
        );
        if let Some(dir) = path.parent()
            && !split
            && !dir.as_os_str().is_empty()
        {
            std::fs::create_dir_all(dir)
                .map_err(|e| real(format!("cannot create {}: {e}", dir.display())))?;
        }
        let werr = |e: String| real(format!("{}: {e}", path.display()));
        // Formats whose rows are never rejected are written on their own
        // thread, when there is a CPU for it and no step is being timed.
        let threads = !self.shared.profile_steps && hoppin_core::limits::threads() > 1;
        let start = |make: MakeOut| -> Result<Box<dyn FileOut>, Fail> {
            if threads {
                Ok(Box::new(ThreadedOut::start(make, &spec.schema)?))
            } else {
                Ok(make())
            }
        };
        let mut sink: Box<dyn FileOut> = match &step.kind {
            StepKind::ReferenceOutput(c) => {
                let file = OutputFile::create(&path).map_err(|e| werr(e.to_string()))?;
                Box::new(super::outputs::ReferenceOut(Some(
                    crate::reference::SnapshotWriter::new(
                        file,
                        c.reference.clone(),
                        c.version.clone(),
                    )
                    .map_err(werr)?,
                )))
            }
            StepKind::CsvOutput {
                quote_all,
                header,
                footer,
                line_ending,
                ending_line,
                enclosure,
                trim_columns,
                null_tokens,
                hop_compat,
                hop_enclosure_fix_disabled,
                header_when_empty,
                validate_csv,
                null_token,
                encoding: enc,
                delimiter: del,
                file_column,
                ..
            } => {
                let options = ConvertOptions {
                    quote_all: *quote_all,
                    line_ending: line_ending.as_ref().map(|ending| {
                        if ending == "native" {
                            if cfg!(windows) {
                                "crlf".to_string()
                            } else {
                                "lf".to_string()
                            }
                        } else {
                            ending.clone()
                        }
                    }),
                    quote: crate::definition::csv_enclosure(enclosure.as_deref())
                        .map_err(|e| real(format!("step `{}`: {e}", step.name)))?,
                    null_token: null_token.clone(),
                    encoding: encoding(enc, step).map_err(Fail::Real)?,
                    delimiter: if *hop_compat && del.as_deref() == Some("") {
                        0
                    } else {
                        delimiter(del, step).map_err(Fail::Real)?
                    },
                    ..ConvertOptions::default()
                };
                if *hop_compat
                    && matches!(
                        options.encoding,
                        TextEncoding::Utf16Le | TextEncoding::Utf16Be
                    )
                {
                    return Err(real(format!(
                        "step `{}`: Hop UTF-16 output BOM handling is not supported",
                        step.name
                    )));
                }
                if !hop_compat && (*validate_csv || *hop_enclosure_fix_disabled) {
                    return Err(real(format!(
                        "step `{}`: validate-csv and hop-enclosure-fix-disabled require hop-compat",
                        step.name
                    )));
                }
                if (options.quote != 0 && options.quote == options.delimiter)
                    || options.quote == b'\n'
                    || options.quote == b'\r'
                {
                    return Err(real(format!(
                        "step `{}`: enclosure conflicts with delimiter or newline",
                        step.name
                    )));
                }
                if options.quote == 0 && *quote_all && !hop_compat {
                    return Err(real(format!(
                        "step `{}`: quote-all requires an enclosure",
                        step.name
                    )));
                }
                let can_reject_nothing = (*hop_compat
                    || options.line_ending.as_deref() != Some("none"))
                    && matches!(options.encoding, TextEncoding::Utf8 | TextEncoding::Utf8Bom);
                let (footer, header) = (*footer, *header);
                let trailer = ending_line.clone();
                let trim = trim_columns.clone();
                let nulls = null_tokens.clone();
                let (hop, fix, validate) =
                    (*hop_compat, *hop_enclosure_fix_disabled, *validate_csv);
                let header_when_empty = *header_when_empty;
                let build = move |file: OutputFile| -> CsvSink<CsvTarget> {
                    let name = file.target().to_string_lossy().into_owned();
                    let sink = CsvSink::new(CsvTarget::new(file), &options, name)
                        .with_footer(footer)
                        .with_trailer(trailer.clone())
                        .with_trim_columns(trim.clone())
                        .with_null_tokens(nulls.clone())
                        .with_hop_format(hop, fix, validate)
                        .with_header_when_empty(header_when_empty);
                    if header { sink } else { sink.without_header() }
                };
                if let Some(column) = file_column {
                    // `path` is the template under the pipeline's folder:
                    // the folder is what is left without the template.
                    let template = match &step.kind {
                        StepKind::CsvOutput { file, .. } => file.clone(),
                        _ => unreachable!("checked"),
                    };
                    let base = path
                        .ancestors()
                        .nth(Path::new(&template).components().count())
                        .map(Path::to_path_buf)
                        .unwrap_or_default();
                    let sink: Box<dyn FileOut> = Box::new(SplitCsvOut::new(
                        column.clone(),
                        template,
                        base,
                        Box::new(build),
                    ));
                    let mut sink = sink;
                    sink.begin(&spec.schema)?;
                    return Ok(Sink::File {
                        sink,
                        rep,
                        step: step.name.clone(),
                    });
                }
                let file = OutputFile::create(&path).map_err(|e| werr(e.to_string()))?;
                // A row can only be rejected for these, so without them the
                // writing can go on its own thread.
                let never_rejects = null_token.is_none()
                    && null_tokens.is_empty()
                    && trim_columns.is_empty()
                    && !*validate_csv
                    && can_reject_nothing;
                let make = move || -> Box<dyn FileOut> { Box::new(CsvOut(Some(build(file)))) };
                if never_rejects {
                    start(Box::new(make))?
                } else {
                    make()
                }
            }
            StepKind::ExcelOutput { .. } => Box::new(XlsxOut {
                sink: XlsxSink::create(temp_name(&path)).map_err(|e| werr(e.message))?,
                temp: temp_name(&path),
                target: path.clone(),
                done: false,
                temp_owned: true,
            }),
            StepKind::JsonOutput { format, .. } => {
                let format = crate::json::JsonFormat::parse(format.as_deref())
                    .map_err(real)?
                    .unwrap_or(crate::json::JsonFormat::Lines);
                let file = OutputFile::create(&path).map_err(|e| werr(e.to_string()))?;
                let writer = crate::json::JsonWriter::new(file, format);
                let path = path.clone();
                start(Box::new(move || Box::new(JsonOut(writer, path))))?
            }
            StepKind::JsonBlockFile {
                options,
                create_empty,
                ..
            } => Box::new(JsonBlockFileOut(crate::reliability::BlockFile::new(
                path.clone(),
                options.as_ref().clone(),
                *create_empty,
            ))),
            StepKind::JsonGroupFile {
                config,
                key_elements,
                newline,
                create_empty,
                ..
            } => Box::new(JsonGroupFileOut(
                crate::json_group::JsonFile::new(
                    path.clone(),
                    config.as_ref().clone(),
                    key_elements.clone(),
                    *newline,
                    *create_empty,
                )
                .map_err(real)?,
            )),
            StepKind::XmlOutput {
                template,
                compact,
                empty_elements,
                ..
            } => {
                let template = crate::xml_out::Template::parse(template)
                    .map_err(|e| real(format!("`template`: {e}")))?;
                let file = OutputFile::create(&path).map_err(|e| werr(e.to_string()))?;
                let writer =
                    crate::xml_out::XmlWriter::new(file, template, *compact, *empty_elements);
                let name = step.name.clone();
                start(Box::new(move || Box::new(XmlOut(writer, name))))?
            }
            StepKind::ParquetOutput {
                compression,
                rows_per_file,
                ..
            } => {
                let compression = crate::parquet::ParquetCompression::parse(compression.as_deref())
                    .map_err(real)?;
                if path.to_string_lossy().contains("{split}") {
                    let mut sink: Box<dyn FileOut> =
                        Box::new(super::outputs::SplitParquetOut::new(
                            path.clone(),
                            compression,
                            *rows_per_file,
                        ));
                    sink.begin(&spec.schema)?;
                    return Ok(Sink::File {
                        sink,
                        rep,
                        step: step.name.clone(),
                    });
                }
                let file = OutputFile::create(&path).map_err(|e| werr(e.to_string()))?;
                let writer = crate::parquet::ParquetWriter::new(file, compression);
                let path = path.clone();
                start(Box::new(move || Box::new(ParquetOut(writer, path))))?
            }
            StepKind::FormatOutput(o) => {
                let file = OutputFile::create(&path).map_err(|e| werr(e.to_string()))?;
                let writer = o.format.writer(file).map_err(real)?;
                let path = path.clone();
                start(Box::new(move || {
                    Box::new(super::outputs::FormatOut(writer, path))
                }))?
            }
            _ => unreachable!("only outputs"),
        };
        sink.begin(&spec.schema)?;
        Ok(Sink::File {
            sink,
            rep,
            step: step.name.clone(),
        })
    }

    /// Ends the rows: queues get `End`, an output is finished (not yet
    /// committed).
    pub(super) fn close(sink: Sink) -> Result<(Option<StepReport>, Option<Pending>), Fail> {
        match sink {
            Sink::Outs(o) => {
                o.end()?;
                Ok((None, None))
            }
            Sink::File {
                mut sink, mut rep, ..
            } => {
                timed(&mut rep.processing_ns, || sink.finish())?;
                Ok((Some(rep), sink.pending()))
            }
            Sink::Db { w, rep } => Ok((Some(rep), w.map(Pending::Db))),
        }
    }

    /// Counts so far, for a run watched live.
    pub(super) fn publish(&self, sink: &Sink) {
        if self.shared.progress.is_none() {
            return;
        }
        for u in &self.units {
            self.shared.report(&u.rep);
        }
        match sink {
            Sink::File { rep, .. } | Sink::Db { rep, .. } => self.shared.report(rep),
            Sink::Outs(_) => {}
        }
    }

    pub(super) fn reports(self, sink_rep: Option<StepReport>) -> Vec<StepReport> {
        self.units
            .into_iter()
            .map(|u| u.rep)
            .chain(sink_rep)
            .collect()
    }
}

/// Runs one row through `units` and on to the sink.
pub(super) fn push_through(
    units: &mut [Unit],
    shared: &Shared,
    mut row: Row,
    sink: &mut Sink,
) -> Result<(), Fail> {
    let n = units.len();
    for k in 0..n {
        let (head, rest) = units.split_at_mut(k + 1);
        let u = &mut head[k];
        if let Some(breakpoint) = &shared.breakpoint
            && breakpoint.step() == u.step.name
        {
            breakpoint
                .observe(&row, shared.cancel.as_deref(), &shared.stop)
                .map_err(Fail::Real)?;
        }
        u.rep.rows_in += 1;
        let Some(t) = u.t.as_mut() else {
            u.rep.rows_out += 1;
            continue;
        };
        let last = k + 1 == n;
        let original = (last && sink.has_false()).then(|| row.clone());
        // A transform can modify fields before it rejects a later field.  The
        // replay record must match the schema at the transform's input.
        let replay_input = shared.reject_log.as_ref().map(|_| row.clone());
        match timed(&mut u.rep.processing_ns, || t.apply(row))? {
            Outcome::Keep(r) => {
                u.rep.rows_out += 1;
                row = r;
            }
            Outcome::Hold => return Ok(()),
            Outcome::Many(rows) => {
                u.rep.rows_out += rows.len() as u64;
                for r in rows {
                    push_through(rest, shared, r, sink)?;
                }
                return Ok(());
            }
            Outcome::Clones {
                row,
                count,
                flag,
                number,
            } => {
                for r in crate::transform::clone_rows(row, count, flag, number) {
                    u.rep.rows_out += 1;
                    push_through(rest, shared, r, sink)?;
                }
                return Ok(());
            }
            Outcome::Skip => {
                match (original, &mut *sink) {
                    (Some(r), Sink::Outs(o)) => {
                        u.rep.to_false += 1;
                        to_all(&mut o.falses, r)?;
                    }
                    _ => u.rep.skipped += 1,
                }
                return Ok(());
            }
            Outcome::Reject {
                row: r,
                reason,
                column,
            } => {
                match &mut *sink {
                    Sink::Outs(o) if last && !o.errors.is_empty() => {
                        u.rep.to_error += 1;
                        let at = r.row;
                        o.send_error(r.values, u.width, at, &u.step.name, column, reason)?;
                    }
                    _ => {
                        u.rep.reject(column.as_deref(), &reason);
                        let mut location = Location::file(&u.step.name).with_row(r.row);
                        location.column = column;
                        shared.reject_with_row(
                            &u.step.name,
                            Rejected {
                                location,
                                reason,
                                raw: r.values.iter().map(ToString::to_string).collect(),
                            },
                            Some((&u.input_schema, replay_input.as_ref().unwrap_or(&r))),
                        );
                    }
                }
                return Ok(());
            }
        }
    }
    sink.deliver(row, shared)
}

/// Runs a segment's rows from `next` (batches) and closes it.
pub(super) fn run_segment(
    mut seg: Segment,
    mut next: impl FnMut(&mut Segment, &mut Sink) -> Result<bool, Fail>,
) -> (Vec<StepReport>, Result<Pendings, Fail>) {
    let mut sink = match seg.open() {
        Ok(s) => s,
        Err(f) => return (seg.reports(None), Err(f)),
    };
    if seg.shared.profile_steps {
        for unit in &mut seg.units {
            unit.rep.processing_ns = Some(0);
        }
        match &mut sink {
            Sink::File { rep, .. } | Sink::Db { rep, .. } => rep.processing_ns = Some(0),
            Sink::Outs(_) => {}
        }
    }
    let result = (|| -> Result<(), Fail> {
        while next(&mut seg, &mut sink)? {
            seg.shared.check()?;
            seg.publish(&sink);
        }
        seg.drain(&mut sink)
    })();
    match result {
        Ok(()) => match Segment::close(sink) {
            Ok((rep, pending)) => {
                let mut list = Vec::new();
                if let (Some(p), Some(r)) = (pending, rep.as_ref()) {
                    list.push((r.name.clone(), p));
                }
                for u in &mut seg.units {
                    if let Some(c) = u.t.as_mut().and_then(|t| t.pending()) {
                        list.push((u.step.name.clone(), Pending::Step(c)));
                    }
                }
                (seg.reports(rep), Ok(list))
            }
            Err(f) => (seg.reports(None), Err(f)),
        },
        Err(mut f) => {
            // An output on its own thread may have failed on an earlier row.
            if let Sink::File { sink, .. } = &mut sink
                && let Err(earlier) = sink.settle()
            {
                f = earlier.into();
            }
            let rep = match sink {
                Sink::File { rep, .. } => Some(rep),
                Sink::Db { w, rep } => {
                    if let Some(w) = w {
                        w.abort();
                    }
                    Some(rep)
                }
                Sink::Outs(_) => None,
            };
            (seg.reports(rep), Err(f))
        }
    }
}

pub(super) fn spawn_input(
    step: StepDef,
    endpoint: Endpoint,
    point: Option<crate::checkpoint::Point>,
    cached: Option<Arc<crate::runner::CachedRows>>,
) -> (InputThread, Result<Schema, String>) {
    let name = step.name.clone();
    let (schema_tx, schema_rx) = sync_channel::<Result<Schema, String>>(1);
    let (go_tx, go_rx) = sync_channel::<Segment>(1);
    let handle = thread::spawn(move || -> Done {
        let mut rep = step_report(&step);
        let source: Result<Box<dyn hoppin_core::data::RecordSource>, String> = match cached {
            Some(_) if matches!(step.kind, StepKind::ReferenceInput(_)) => {
                Err("pinned reference input cannot be replaced by unverified cached rows".into())
            }
            Some(data) => Ok(Box::new(crate::runner::CachedSource::new(
                step.name.clone(),
                data,
            ))),
            None => open_source(&step, &endpoint, point),
        };
        let mut source = match source {
            Ok(s) => s,
            Err(e) => {
                let _ = schema_tx.send(Err(e.clone()));
                return Err((vec![rep], Fail::Real(e)));
            }
        };
        let schema = source.schema().clone();
        let width = schema.fields.len();
        let _ = schema_tx.send(Ok(schema));
        let Ok(seg) = go_rx.recv() else {
            // Only checking (`--check`) or another step failed to open.
            return Ok((vec![rep], Vec::new()));
        };
        let trace = seg.shared.reference_trace.clone();
        let reference_id = if let Some(data) = source.reference_version() {
            match trace.begin(&seg.shared.pipeline, &step.name, data) {
                Ok(id) => Some(id),
                Err(e) => return Err((vec![rep], Fail::Real(e))),
            }
        } else {
            None
        };
        if seg.shared.profile_steps {
            rep.processing_ns = Some(0);
        }
        let steps = parallel::eligible(&seg);
        let copies = match steps {
            0 => None,
            // A step that cannot be made again runs on this thread.
            n => parallel::copies(&seg, n).ok(),
        };
        let (mut reports, result) = match copies {
            Some(copies) => {
                let shared = seg.shared.clone();
                parallel::run(seg, steps, copies, &step.name, |deal| {
                    deal_rows(&mut *source, &mut rep, &shared, deal);
                })
            }
            None => run_segment(seg, |seg, sink| {
                for _ in 0..BATCH {
                    let Some(item) = timed(&mut rep.processing_ns, || source.next_item())? else {
                        return Ok(false);
                    };
                    rep.rows_in += 1;
                    match item {
                        Item::Row(r) => {
                            rep.rows_out += 1;
                            seg.push(r, sink)?;
                        }
                        Item::Rejected(r) => match sink {
                            Sink::Outs(o) if seg.units.is_empty() && !o.errors.is_empty() => {
                                rep.to_error += 1;
                                let values = r.raw.into_iter().map(Value::Text).collect();
                                o.send_error(
                                    values,
                                    width,
                                    r.location.row.unwrap_or(0),
                                    &step.name,
                                    r.location.column,
                                    r.reason,
                                )?;
                            }
                            _ => {
                                rep.reject(r.location.column.as_deref(), &r.reason);
                                seg.shared.reject(&step.name, r);
                            }
                        },
                    }
                }
                seg.shared.report(&rep);
                Ok(true)
            }),
        };
        if let Some(id) = reference_id
            && let Some(data) = source.reference_version()
        {
            trace.update(id, data);
        }
        reports.insert(0, rep);
        match result {
            Ok(p) => Ok((reports, p)),
            Err(f) => Err((reports, f)),
        }
    });
    let schema = schema_rx
        .recv()
        .unwrap_or_else(|_| Err(format!("step `{name}`: the input stopped before opening")));
    (InputThread { go: go_tx, handle }, schema)
}

/// Reads the input a batch at a time and deals it out to the threads that
/// run the first steps.
fn deal_rows(
    source: &mut dyn hoppin_core::data::RecordSource,
    rep: &mut StepReport,
    shared: &Shared,
    deal: &mut parallel::Deal,
) {
    while shared.check().is_ok() {
        if let Some(unbuilt) = timed(&mut rep.processing_ns, || source.next_unbuilt()) {
            rep.rows_in += unbuilt.rows as u64;
            rep.rows_out += unbuilt.rows as u64;
            if !deal.send(parallel::Feed::Unbuilt(unbuilt.build)) {
                return;
            }
            shared.report(rep);
            continue;
        }
        let mut rows = Vec::with_capacity(BATCH);
        let mut end = None;
        while rows.len() < BATCH && end.is_none() {
            match timed(&mut rep.processing_ns, || source.next_item()) {
                Ok(Some(item)) => {
                    rep.rows_in += 1;
                    match &item {
                        Item::Row(_) => rep.rows_out += 1,
                        Item::Rejected(r) => rep.reject(r.location.column.as_deref(), &r.reason),
                    }
                    rows.push(item);
                }
                Ok(None) => end = Some(parallel::Feed::End),
                Err(e) => end = Some(parallel::Feed::Failed(e.to_string())),
            }
        }
        if !deal.send(parallel::Feed::Rows(rows)) {
            return;
        }
        if let Some(end) = end {
            deal.send(end);
            return;
        }
        shared.report(rep);
    }
}
