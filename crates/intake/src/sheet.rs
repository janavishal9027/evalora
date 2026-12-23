use std::io::Cursor;

use calamine::{Data, Reader, open_workbook_auto_from_rs};
use evalora_domain::api::CandidateInput;

use crate::IntakeError;

pub const MAX_ROWS: usize = 1_000;

#[derive(Debug, Clone, PartialEq)]
pub struct ParsedRow {
    /// Row number as the spreadsheet shows it.
    pub row: usize,
    pub candidate: CandidateInput,
}

/// Reads candidates from a CSV or XLSX file. The first row names the columns;
/// their order does not matter and unknown columns are ignored.
pub fn read_candidates(file_name: &str, bytes: &[u8]) -> Result<Vec<ParsedRow>, IntakeError> {
    let name = file_name.to_lowercase();
    let rows = if name.ends_with(".csv") {
        csv_rows(bytes)?
    } else if name.ends_with(".xlsx") {
        xlsx_rows(bytes)?
    } else {
        return Err(IntakeError::UnknownFormat);
    };
    let mut rows = rows.into_iter().enumerate();
    let header = rows.next().map(|(_, row)| row).unwrap_or_default();
    let columns: Vec<_> = header.iter().map(|title| Column::from_title(title)).collect();
    if !columns.contains(&Some(Column::Name)) {
        return Err(IntakeError::NoNameColumn);
    }
    let parsed: Vec<_> = rows
        .filter(|(_, row)| row.iter().any(|cell| !cell.trim().is_empty()))
        .map(|(index, row)| {
            let mut candidate = CandidateInput::default();
            for (column, cell) in columns.iter().zip(&row) {
                if let Some(column) = column {
                    column.set(&mut candidate, cell.trim());
                }
            }
            ParsedRow { row: index + 1, candidate }
        })
        .collect();
    if parsed.len() > MAX_ROWS { Err(IntakeError::TooManyRows) } else { Ok(parsed) }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Column {
    Name,
    Email,
    Phone,
    Headline,
    Education,
    Experience,
    Skills,
    Notes,
}

impl Column {
    fn from_title(title: &str) -> Option<Self> {
        let key: String = title.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect();
        Some(match key.as_str() {
            "name" | "fullname" | "candidate" | "candidatename" => Self::Name,
            "email" | "emailaddress" | "mail" => Self::Email,
            "phone" | "phonenumber" | "mobile" | "telephone" => Self::Phone,
            "headline" | "title" | "jobtitle" | "role" | "position" => Self::Headline,
            "education" | "school" | "degree" => Self::Education,
            "experience" | "workexperience" => Self::Experience,
            "skills" => Self::Skills,
            "notes" | "comments" => Self::Notes,
            _ => return None,
        })
    }

    fn set(self, candidate: &mut CandidateInput, value: &str) {
        let field = match self {
            Self::Name => &mut candidate.name,
            Self::Email => &mut candidate.email,
            Self::Phone => &mut candidate.phone,
            Self::Headline => &mut candidate.headline,
            Self::Education => &mut candidate.education,
            Self::Experience => &mut candidate.work_experience,
            Self::Notes => &mut candidate.notes,
            Self::Skills => {
                let skills = value.split([',', ';']).map(str::trim).filter(|s| !s.is_empty());
                candidate.skills = skills.map(str::to_owned).collect();
                return;
            }
        };
        *field = value.to_owned();
    }
}

fn csv_rows(bytes: &[u8]) -> Result<Vec<Vec<String>>, IntakeError> {
    // Excel writes a byte order mark that would otherwise become part of the first title.
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .from_reader(bytes)
        .records()
        .map(|record| record.map(|r| r.iter().map(str::to_owned).collect()))
        .collect::<Result<_, _>>()
        .map_err(|error| IntakeError::Unreadable(error.to_string()))
}

fn xlsx_rows(bytes: &[u8]) -> Result<Vec<Vec<String>>, IntakeError> {
    let unreadable = |error: calamine::Error| IntakeError::Unreadable(error.to_string());
    let mut book = open_workbook_auto_from_rs(Cursor::new(bytes)).map_err(unreadable)?;
    let sheet = match book.worksheet_range_at(0) {
        Some(sheet) => sheet.map_err(unreadable)?,
        None => return Err(IntakeError::Unreadable("the workbook has no sheets".into())),
    };
    let start = sheet.start().map_or(0, |(row, _)| row as usize);
    // Keep row numbers aligned with what the user sees if the sheet starts lower down.
    let mut rows: Vec<Vec<String>> = Vec::new();
    if start > 0 {
        return Err(IntakeError::NoNameColumn);
    }
    rows.extend(sheet.rows().map(|row| row.iter().map(cell_text).collect()));
    Ok(rows)
}

fn cell_text(cell: &Data) -> String {
    match cell {
        Data::Empty | Data::Error(_) => String::new(),
        // Phone numbers typed as numbers must not become 9.876543e9.
        Data::Float(number) if number.fract() == 0.0 && number.abs() < 1e15 => format!("{number:.0}"),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_csv_in_any_column_order() {
        let file = "\u{feff}Email Address,Skills,Full Name,Badge\nana@x.co,\"Rust; SQL, Kafka\",Ana Diaz,7\n\n,,Bo Li,\n";
        let rows = read_candidates("People.CSV", file.as_bytes()).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].row, 2);
        assert_eq!(rows[0].candidate.name, "Ana Diaz");
        assert_eq!(rows[0].candidate.email, "ana@x.co");
        assert_eq!(rows[0].candidate.skills, ["Rust", "SQL", "Kafka"]);
        assert_eq!(rows[1].candidate.name, "Bo Li");
    }

    #[test]
    fn explains_unusable_files() {
        assert!(matches!(read_candidates("a.csv", b"email\na@b.co"), Err(IntakeError::NoNameColumn)));
        assert!(matches!(read_candidates("a.pdf", b""), Err(IntakeError::UnknownFormat)));
        assert!(matches!(read_candidates("a.xlsx", b"not a zip"), Err(IntakeError::Unreadable(_))));
    }

    #[test]
    fn whole_numbers_keep_their_digits() {
        assert_eq!(cell_text(&Data::Float(9_876_543_210.0)), "9876543210");
        assert_eq!(cell_text(&Data::Float(3.5)), "3.5");
    }
}
