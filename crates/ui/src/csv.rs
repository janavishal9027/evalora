//! Spreadsheet files for exports.

use evalora_domain::api::Page;
use serde::de::DeserializeOwned;

use crate::api::{Outcome, with_query};
use crate::state::App;

/// Loads everything a list shows with its current filters.
pub async fn load_all<T: DeserializeOwned>(app: App, path: &str, query: &[(&str, &str)]) -> Outcome<Vec<T>> {
    let mut items = Vec::new();
    loop {
        let offset = items.len().to_string();
        let query = [query, &[("limit", "100"), ("offset", &offset)]].concat();
        let page: Page<T> = app.api.get(&with_query(path, &query)).await?;
        let is_last = page.items.is_empty();
        items.extend(page.items);
        if is_last || items.len() as i64 >= page.total {
            return Ok(items);
        }
    }
}

/// Offers the rows as a CSV file, which every spreadsheet program opens.
pub fn export(app: App, name: &'static str, head: &[&str], rows: &[Vec<String>]) {
    app.save(name, "text/csv", format!("\u{feff}{}", text(head, rows)));
}

fn text(head: &[&str], rows: &[Vec<String>]) -> String {
    let head = head.iter().map(|cell| (*cell).to_owned()).collect::<Vec<_>>();
    std::iter::once(&head)
        .chain(rows)
        .map(|row| row.iter().map(|value| cell(value)).collect::<Vec<_>>().join(",") + "\r\n")
        .collect()
}

fn cell(value: &str) -> String {
    // Spreadsheets run text that starts like this as a formula, and candidates type their own names.
    let is_formula = value.starts_with(['=', '+', '-', '@', '\t', '\r']) && value.parse::<f64>().is_err();
    let value = if is_formula { format!("'{value}") } else { value.to_owned() };
    if value.contains([',', '"', '\n', '\r']) { format!("\"{}\"", value.replace('"', "\"\"")) } else { value }
}

#[cfg(test)]
mod tests {
    use super::text;

    #[test]
    fn cells_are_quoted_and_never_formulas() {
        let row = |cells: [&str; 2]| cells.map(str::to_owned).to_vec();
        let rows = [row(["Ada \"A\", Dr.", "-1.5"]), row(["=HYPERLINK(\"x\")", "+49 30 1"])];
        assert_eq!(
            text(&["Name", "Score"], &rows),
            "Name,Score\r\n\"Ada \"\"A\"\", Dr.\",-1.5\r\n\"'=HYPERLINK(\"\"x\"\")\",'+49 30 1\r\n"
        );
    }
}
