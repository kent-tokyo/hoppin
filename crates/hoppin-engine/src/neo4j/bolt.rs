//! The Bolt protocol (4.4 and 5.0), for Memgraph and Neo4j.

use std::io::{Read, Write};

use serde_json::{Map, Value as J};

use super::Records;
use super::wire::{Address, Stream, connect};

pub(super) struct Bolt {
    stream: Box<dyn Stream>,
}

const SUCCESS: u8 = 0x70;
const RECORD: u8 = 0x71;
const FAILURE: u8 = 0x7F;

impl Bolt {
    pub(super) fn open(address: &Address, tls: bool) -> Result<Bolt, String> {
        let mut stream = connect(&address.host, address.port, tls)?;
        let io = |e: std::io::Error| format!("{}: {e}", address.host);
        let mut hello = vec![0x60, 0x60, 0xB0, 0x17];
        for (major, minor) in [(5u8, 0u8), (4, 4), (4, 3), (4, 1)] {
            hello.extend([0, 0, minor, major]);
        }
        stream.write_all(&hello).map_err(io)?;
        let mut version = [0u8; 4];
        stream.read_exact(&mut version).map_err(io)?;
        if version[3] == 0 {
            return Err(format!(
                "{}: no Bolt version in common; is this the Bolt port (7687)?",
                address.host
            ));
        }
        let mut bolt = Bolt { stream };
        let mut extra = Map::new();
        extra.insert("user_agent".into(), J::from("hoppin"));
        if address.user.is_empty() {
            extra.insert("scheme".into(), J::from("none"));
        } else {
            extra.insert("scheme".into(), J::from("basic"));
            extra.insert("principal".into(), J::from(address.user.clone()));
            extra.insert("credentials".into(), J::from(address.password.clone()));
        }
        bolt.send(0x01, &[J::Object(extra)])?;
        bolt.summary()?;
        Ok(bolt)
    }

    fn send(&mut self, tag: u8, fields: &[J]) -> Result<(), String> {
        let mut message = vec![0xB0 | fields.len() as u8, tag];
        for field in fields {
            pack(field, &mut message);
        }
        let mut out = Vec::with_capacity(message.len() + 8);
        for chunk in message.chunks(0xFFFF) {
            out.extend((chunk.len() as u16).to_be_bytes());
            out.extend(chunk);
        }
        out.extend([0, 0]);
        self.stream
            .write_all(&out)
            .map_err(|e| format!("the Bolt connection failed: {e}"))
    }

    /// The next message: its tag and first field.
    fn receive(&mut self) -> Result<(u8, J), String> {
        let lost = |e: std::io::Error| format!("the Bolt connection failed: {e}");
        let mut message = Vec::new();
        loop {
            let mut size = [0u8; 2];
            self.stream.read_exact(&mut size).map_err(lost)?;
            let size = u16::from_be_bytes(size) as usize;
            if size == 0 {
                // An empty chunk before any data only keeps the line open.
                if message.is_empty() {
                    continue;
                }
                break;
            }
            let at = message.len();
            if at + size > 256 * 1024 * 1024 {
                return Err("the Bolt answer is larger than 256 MB".into());
            }
            message.resize(at + size, 0);
            self.stream.read_exact(&mut message[at..]).map_err(lost)?;
        }
        if message.len() < 2 || message[0] & 0xF0 != 0xB0 {
            return Err("the Bolt answer is not a message".into());
        }
        let tag = message[1];
        let mut at = 2;
        let field = if message[0] & 0x0F > 0 {
            unpack(&message, &mut at, 0)?
        } else {
            J::Null
        };
        Ok((tag, field))
    }

    /// The metadata of the SUCCESS that ends a request.
    fn summary(&mut self) -> Result<J, String> {
        let (tag, field) = self.receive()?;
        match tag {
            SUCCESS => Ok(field),
            FAILURE => Err(failure(&field)),
            _ => Err("the Bolt answer is out of order".into()),
        }
    }

    fn statement(&mut self, statement: &str, parameters: &J) -> Result<Records, String> {
        self.send(
            0x10,
            &[
                J::from(statement),
                parameters.clone(),
                J::Object(Map::new()),
            ],
        )?;
        let head = self.summary()?;
        let fields = super::strings(&head["fields"]);
        let mut all = Map::new();
        all.insert("n".into(), J::from(-1));
        self.send(0x3F, &[J::Object(all)])?;
        let mut rows = Vec::new();
        loop {
            let (tag, field) = self.receive()?;
            match tag {
                RECORD => rows.push(field.as_array().cloned().unwrap_or_default()),
                SUCCESS => break,
                FAILURE => return Err(failure(&field)),
                _ => return Err("the Bolt answer is out of order".into()),
            }
        }
        Ok(Records { fields, rows })
    }

    /// One statement commits by itself (index statements must); several
    /// run in one transaction.
    pub(super) fn run(&mut self, statements: &[(&str, &J)]) -> Result<Vec<Records>, String> {
        // Memgraph refuses index and constraint statements inside a
        // transaction.
        let schema = statements.iter().any(|(s, _)| {
            let s = s.trim_start().to_ascii_uppercase();
            [
                "CREATE INDEX",
                "DROP INDEX",
                "CREATE CONSTRAINT",
                "DROP CONSTRAINT",
                "DROP ALL",
            ]
            .iter()
            .any(|p| s.starts_with(p))
        });
        let together = statements.len() > 1 && !schema;
        if together {
            self.send(0x11, &[J::Object(Map::new())])?;
            self.summary()?;
        }
        let out = statements
            .iter()
            .map(|(s, p)| self.statement(s, p))
            .collect::<Result<Vec<_>, _>>()?;
        if together {
            self.send(0x12, &[])?;
            self.summary()?;
        }
        Ok(out)
    }
}

fn failure(meta: &J) -> String {
    format!(
        "{}: {}",
        meta["code"].as_str().unwrap_or("error"),
        meta["message"].as_str().unwrap_or("")
    )
}

fn pack(value: &J, out: &mut Vec<u8>) {
    let sized = |out: &mut Vec<u8>, tiny: u8, wide: u8, n: usize| {
        if n < 16 {
            out.push(tiny | n as u8);
        } else if n <= 0xFF {
            out.extend([wide, n as u8]);
        } else if n <= 0xFFFF {
            out.push(wide + 1);
            out.extend((n as u16).to_be_bytes());
        } else {
            out.push(wide + 2);
            out.extend((n as u32).to_be_bytes());
        }
    };
    match value {
        J::Null => out.push(0xC0),
        J::Bool(b) => out.push(if *b { 0xC3 } else { 0xC2 }),
        J::Number(n) => match n.as_i64() {
            Some(i) if (-16..128).contains(&i) => out.push(i as u8),
            Some(i) => {
                out.push(0xCB);
                out.extend(i.to_be_bytes());
            }
            None => {
                out.push(0xC1);
                out.extend(n.as_f64().unwrap_or(f64::NAN).to_be_bytes());
            }
        },
        J::String(s) => {
            sized(out, 0x80, 0xD0, s.len());
            out.extend(s.as_bytes());
        }
        J::Array(a) => {
            sized(out, 0x90, 0xD4, a.len());
            for x in a {
                pack(x, out);
            }
        }
        J::Object(o) => {
            sized(out, 0xA0, 0xD8, o.len());
            for (k, x) in o {
                pack(&J::from(k.as_str()), out);
                pack(x, out);
            }
        }
    }
}

fn unpack(data: &[u8], at: &mut usize, depth: u32) -> Result<J, String> {
    let short = || "the Bolt answer is cut short".to_string();
    if depth > 64 {
        return Err("the Bolt answer nests too deeply".into());
    }
    let take = |at: &mut usize, n: usize| -> Result<&[u8], String> {
        let bytes = data.get(*at..at.saturating_add(n)).ok_or_else(short)?;
        *at += n;
        Ok(bytes)
    };
    let number = |at: &mut usize, n: usize| -> Result<u64, String> {
        Ok(take(at, n)?.iter().fold(0, |v, b| v << 8 | u64::from(*b)))
    };
    let marker = take(at, 1)?[0];
    // Kind (string, list, map) and size of the sized markers.
    let (kind, size) = match marker {
        0x80..=0xBF => (marker & 0xF0, (marker & 0x0F) as usize),
        0xD0..=0xD2 => (0x80, number(at, 1 << (marker - 0xD0))? as usize),
        0xD4..=0xD6 => (0x90, number(at, 1 << (marker - 0xD4))? as usize),
        0xD8..=0xDA => (0xA0, number(at, 1 << (marker - 0xD8))? as usize),
        0xCC..=0xCE => {
            let n = number(at, 1 << (marker - 0xCC))? as usize;
            take(at, n)?;
            return Err("byte arrays are not supported".into());
        }
        0xC0 => return Ok(J::Null),
        0xC2 => return Ok(J::Bool(false)),
        0xC3 => return Ok(J::Bool(true)),
        0xC1 => return Ok(J::from(f64::from_bits(number(at, 8)?))),
        0xC8 => return Ok(J::from(number(at, 1)? as i8)),
        0xC9 => return Ok(J::from(number(at, 2)? as i16)),
        0xCA => return Ok(J::from(number(at, 4)? as i32)),
        0xCB => return Ok(J::from(number(at, 8)? as i64)),
        0x00..=0x7F | 0xF0..=0xFF => return Ok(J::from(marker as i8)),
        _ => return Err(format!("unknown Bolt marker {marker:#x}")),
    };
    Ok(match kind {
        0x80 => J::String(String::from_utf8_lossy(take(at, size)?).into_owned()),
        0x90 => {
            let mut list = Vec::new();
            for _ in 0..size {
                list.push(unpack(data, at, depth + 1)?);
            }
            J::Array(list)
        }
        0xA0 => {
            let mut map = Map::new();
            for _ in 0..size {
                let key = unpack(data, at, depth + 1)?;
                let value = unpack(data, at, depth + 1)?;
                map.insert(key.as_str().unwrap_or_default().into(), value);
            }
            J::Object(map)
        }
        // A structure: a node or relationship gives its properties, any
        // other (dates, paths) the list of its fields.
        _ => {
            let tag = take(at, 1)?[0];
            let mut fields = Vec::new();
            for _ in 0..size {
                fields.push(unpack(data, at, depth + 1)?);
            }
            match (tag, fields.len()) {
                (b'N', 3..) => fields.swap_remove(2),
                (b'R', 5..) => fields.swap_remove(4),
                _ => J::Array(fields),
            }
        }
    })
}
