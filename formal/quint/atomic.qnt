// `hoppin run --atomic-incremental` (crates/hoppin-engine/src/incremental.rs).
//
// Processes run the same named job. A process reads the last record of the
// ledger once, when it starts, and then goes on from memory: it reads one page
// of the source after its position and commits the rows together with the next
// record. The record's marker holds its number and is a primary key, so of two
// processes with the same number one fails. Any process can be killed at any
// point.
//
// With a lookback (LOOKBACK > 0, upsert output) a process first fixes a
// window: the last closed position `prev` and the newest row `upper`. It saves
// the window in a record of its own, pages through (prev - LOOKBACK, upper],
// and closes the window with the last page. A process that finds an open window
// goes on with it.
//
// Rows are numbers in the order of the incremental column. Without a lookback
// they arrive in that order, as the documentation requires. With one, a row
// may also arrive up to LOOKBACK behind the newest row.
//
// Each action is something a real `hoppin` does between two points where the
// tests can hold it (see replay/).
module atomic {
  // "none", or a broken design: "ledger-first", "split-commit", "no-fence",
  // "no-lookback", "full-page-closes".
  const BUG: str
  const LOOKBACK: int
  const MAX_ROW: int
  const MAX_KILLS: int
  // With a lookback every run adds records; this ends the model.
  const MAX_RUNS: int

  pure val PROCESSES = Set("p1", "p2")
  pure val ROWS = 1.to(MAX_ROW)
  pure val BATCH = 2

  // A ledger record. `open`: its window is not finished. `started`: a page of
  // the window was read. `seen` is not stored by Hoppin: the rows that were
  // there when the window was fixed.
  type Record = {
    mark: int, open: bool, started: bool, prev: int, upper: int, seen: Set[int]
  }

  // What a process is about to do for record `number`: "idle", "window" (fix
  // it), "read" (a page), "write" (rows and record), "second" (broken designs
  // only: the second of two transactions).
  type At = { doing: str, number: int }

  // What a process has in memory.
  type Memory = { since: int, window: Record, rows: Set[int], record: Record }

  var source: Set[int]
  var written: int -> int       // how many times a row is in the output
  var ledger: List[Record]
  var at: str -> At
  var ended: str -> str         // "none", "ok", "failed", "killed"
  var memory: str -> Memory
  var owed: str -> Set[int]     // the source when a process started
  var kills: int
  var runs: int

  pure val NOTHING: Record =
    { mark: 0, open: false, started: false, prev: 0, upper: 0, seen: Set() }
  pure val IDLE = { doing: "idle", number: 0 }
  pure val EMPTY = { since: 0, window: NOTHING, rows: Set(), record: NOTHING }

  pure def newest(rows: Set[int]): int = rows.fold(0, (a, b) => if (a > b) a else b)
  pure def page(rows: Set[int]): Set[int] =
    rows.filter(r => rows.filter(q => q < r).size() < BATCH)
  val last = if (ledger.length() == 0) NOTHING else ledger[ledger.length() - 1]

  action init = all {
    source' = Set(),
    written' = ROWS.mapBy(_ => 0),
    ledger' = [],
    at' = PROCESSES.mapBy(_ => IDLE),
    ended' = PROCESSES.mapBy(_ => "none"),
    memory' = PROCESSES.mapBy(_ => EMPTY),
    owed' = PROCESSES.mapBy(_ => Set()),
    kills' = 0,
    runs' = 0,
  }

  action unchanged_db = all { source' = source, written' = written, ledger' = ledger }
  action unchanged_counts = all { kills' = kills, runs' = runs }

  action stop(p: str, how: str): bool = all {
    at' = at.set(p, IDLE),
    ended' = ended.set(p, how),
    memory' = memory.set(p, EMPTY),
  }

  action goto(p: str, doing: str, number: int, m: Memory): bool = all {
    at' = at.set(p, { doing: doing, number: number }),
    ended' = ended,
    memory' = memory.set(p, m),
  }

  action arrive = {
    nondet row = ROWS.oneOf()
    all {
      not(source.contains(row)),
      source == Set() or row > newest(source) - LOOKBACK,
      source' = source.union(Set(row)),
      written' = written, ledger' = ledger,
      at' = at, ended' = ended, memory' = memory, owed' = owed,
      unchanged_counts,
    }
  }

  // Reads the ledger.
  action start = {
    nondet p = PROCESSES.oneOf()
    val number = ledger.length() + 1
    all {
      at.get(p) == IDLE,
      LOOKBACK == 0 or runs < MAX_RUNS,
      if (LOOKBACK > 0 and not(last.open))
        goto(p, "window", number, { ...EMPTY, since: last.mark })
      else
        goto(p, "read", number, {
          ...EMPTY,
          window: last,
          since: if (last.open and not(last.started)) 0 else last.mark,
        }),
      owed' = owed.set(p, source),
      unchanged_db,
      kills' = kills,
      runs' = if (LOOKBACK > 0) runs + 1 else runs,
    }
  }

  // Fixes the window up to the newest row, or the last position when no row
  // comes after it.
  action fix_window = {
    nondet p = PROCESSES.oneOf()
    val prev = memory.get(p).since
    val upper = newest(source.union(Set(prev)))
    val window = {
      mark: upper, open: true, started: false, prev: prev, upper: upper, seen: source
    }
    all {
      at.get(p).doing == "window",
      if (upper == 0) stop(p, "ok")
      else goto(p, "write", at.get(p).number,
        { ...EMPTY, window: window, record: window }),
      unchanged_db, unchanged_counts, owed' = owed,
    }
  }

  action read_page = {
    nondet p = PROCESSES.oneOf()
    val m = memory.get(p)
    val w = m.window
    val low = if (BUG == "no-lookback") w.prev else w.prev - LOOKBACK
    val rows = page(source.filter(r => and {
      r > m.since,
      LOOKBACK == 0 or (r > low and r <= w.upper),
    }))
    val closes = LOOKBACK > 0 and
      (rows.size() < BATCH or BUG == "full-page-closes")
    val record =
      if (LOOKBACK == 0) { ...NOTHING, mark: newest(rows) }
      else if (closes) { ...NOTHING, mark: w.upper, prev: w.prev, upper: w.upper, seen: w.seen }
      else { ...w, mark: newest(rows), started: true }
    all {
      at.get(p).doing == "read",
      if (LOOKBACK == 0 and rows == Set()) stop(p, "ok")
      else goto(p, "write", at.get(p).number, { ...m, rows: rows, record: record }),
      unchanged_db, unchanged_counts, owed' = owed,
    }
  }

  // The number of `p`'s record was taken since it read the ledger.
  def taken(p: str): bool = at.get(p).number <= ledger.length()

  action write_rows(rows: Set[int]): bool =
    written' = written.keys().mapBy(r =>
      if (not(rows.contains(r))) written.get(r)
      else if (LOOKBACK > 0) 1
      else written.get(r) + 1)

  action write_record(p: str): bool =
    ledger' =
      if (taken(p)) ledger.replaceAt(at.get(p).number - 1, memory.get(p).record)
      else ledger.append(memory.get(p).record)

  // After a commit: the next page, or the end when the window is closed.
  action committed(p: str): bool = {
    val m = memory.get(p)
    val fixed = m.record.open and not(m.record.started)
    if (LOOKBACK > 0 and not(m.record.open)) stop(p, "ok")
    else goto(p, "read", at.get(p).number + 1,
      { ...m, since: if (fixed) 0 else m.record.mark, rows: Set() })
  }

  // The rows and the record in one transaction.
  action write = {
    nondet p = PROCESSES.oneOf()
    val m = memory.get(p)
    all {
      at.get(p).doing == "write",
      if (BUG == "split-commit") all {
        write_rows(m.rows), ledger' = ledger,
        goto(p, "second", at.get(p).number, m),
      } else if (taken(p) and BUG != "no-fence") all {
        written' = written, ledger' = ledger, stop(p, "failed"),
      } else if (BUG == "ledger-first") all {
        written' = written, write_record(p),
        goto(p, "second", at.get(p).number, m),
      } else all {
        write_rows(m.rows), write_record(p), committed(p),
      },
      source' = source, unchanged_counts, owed' = owed,
    }
  }

  // Only in the broken designs with two transactions.
  action second = {
    nondet p = PROCESSES.oneOf()
    all {
      at.get(p).doing == "second",
      if (BUG == "ledger-first") all {
        write_rows(memory.get(p).rows), ledger' = ledger, committed(p),
      } else if (taken(p)) all {
        written' = written, ledger' = ledger, stop(p, "failed"),
      } else all {
        written' = written, write_record(p), committed(p),
      },
      source' = source, unchanged_counts, owed' = owed,
    }
  }

  action end_killed(p: str): bool = all {
    kills < MAX_KILLS,
    kills' = kills + 1, runs' = runs,
    stop(p, "killed"),
    unchanged_db, owed' = owed,
  }

  action kill = {
    nondet p = PROCESSES.oneOf()
    all { at.get(p) != IDLE, end_killed(p) }
  }

  // Killed after the rows and the record were sent and before COMMIT.
  action kill_in_transaction = {
    nondet p = PROCESSES.oneOf()
    all { at.get(p).doing == "write", not(taken(p)), end_killed(p) }
  }

  action step = any {
    arrive, start, fix_window, read_page, write, second, kill, kill_in_transaction,
  }

  // No row is written twice.
  val no_duplicate = ROWS.forall(r => written.get(r) <= 1)

  // The saved position never passes a row that is not in the output.
  val no_loss =
    LOOKBACK == 0 implies
      source.forall(r => r <= last.mark implies written.get(r) >= 1)

  // Once a window is closed, the rows that were in it when it was fixed are
  // in the output.
  val window_no_loss =
    (LOOKBACK > 0 and not(last.open)) implies
      last.seen.forall(r =>
        (r > last.prev - LOOKBACK and r <= last.upper) implies written.get(r) >= 1)

  // A run that reports success wrote every row that was there at its start.
  // (With a lookback it may only have finished an older window.)
  val success_is_complete =
    LOOKBACK == 0 implies PROCESSES.forall(p =>
      (at.get(p) == IDLE and ended.get(p) == "ok") implies
        owed.get(p).forall(r => written.get(r) >= 1))

  // Once the kills stop, every row reaches the output (without a lookback:
  // with one the model ends after MAX_RUNS).
  temporal all_vars_fair = and {
    weakFair(start, all_vars),
    weakFair(read_page, all_vars),
    weakFair(write, all_vars),
    weakFair(second, all_vars),
  }
  temporal eventually_all =
    all_vars_fair implies ROWS.forall(r =>
      always(source.contains(r) implies eventually(written.get(r) >= 1)))
  val all_vars = (source, written, ledger, at, ended, memory, owed, kills, runs)
}

// The design as built.
module atomic_ok { import atomic(BUG = "none", LOOKBACK = 0, MAX_ROW = 4, MAX_KILLS = 2, MAX_RUNS = 0).* }
// Fewer rows: the check over time takes far longer than the others.
module atomic_small { import atomic(BUG = "none", LOOKBACK = 0, MAX_ROW = 3, MAX_KILLS = 2, MAX_RUNS = 0).* }
module lookback_ok { import atomic(BUG = "none", LOOKBACK = 2, MAX_ROW = 4, MAX_KILLS = 1, MAX_RUNS = 3).* }

// Broken designs: each must violate something (cases.txt).
module ledger_first { import atomic(BUG = "ledger-first", LOOKBACK = 0, MAX_ROW = 4, MAX_KILLS = 2, MAX_RUNS = 0).* }
module split_commit { import atomic(BUG = "split-commit", LOOKBACK = 0, MAX_ROW = 4, MAX_KILLS = 2, MAX_RUNS = 0).* }
module no_fence { import atomic(BUG = "no-fence", LOOKBACK = 0, MAX_ROW = 4, MAX_KILLS = 2, MAX_RUNS = 0).* }
module no_lookback { import atomic(BUG = "no-lookback", LOOKBACK = 2, MAX_ROW = 4, MAX_KILLS = 1, MAX_RUNS = 3).* }
module full_page_closes { import atomic(BUG = "full-page-closes", LOOKBACK = 2, MAX_ROW = 4, MAX_KILLS = 1, MAX_RUNS = 3).* }
