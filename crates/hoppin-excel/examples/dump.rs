//! Prints how Hoppin reads a spreadsheet: `cargo run -p hoppin-excel --example dump -- FILE [SHEET]`
use hoppin_excel::{ExcelOptions, ExcelReader};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let options = ExcelOptions {
        sheet: args.get(1).map(|s| s.parse().unwrap()),
        ..ExcelOptions::default()
    };
    let mut r = match ExcelReader::open(&args[0], options) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    };
    let i = r.info();
    println!(
        "{} sheet={} sheets={:?} 1904={} header_row={:?}\n  headers={:?}",
        i.format, i.sheet, i.sheets, i.date1904, i.header_row, i.headers
    );
    for (n, row) in r.by_ref().enumerate() {
        match row {
            Ok(row) if n < 12 => println!("  {:>4}: {:?}", row.row, row.cells),
            Ok(_) => {}
            Err(e) => {
                println!("  error: {e}");
                break;
            }
        }
    }
}
