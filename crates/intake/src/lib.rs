//! Reads candidates from spreadsheets, and text from PDFs and web pages.

mod contact;
mod html;
mod sheet;

pub use contact::find_contact_details;
pub use html::html_text;
pub use sheet::{MAX_ROWS, ParsedRow, read_candidates};

#[derive(Debug, thiserror::Error)]
pub enum IntakeError {
    #[error("Upload a .csv or .xlsx file.")]
    UnknownFormat,
    #[error("The file could not be read: {0}")]
    Unreadable(String),
    #[error("The first row needs a \"Name\" column.")]
    NoNameColumn,
    #[error("The file has more than {MAX_ROWS} rows. Split it into smaller files.")]
    TooManyRows,
    #[error("Upload a PDF file.")]
    NotPdf,
    #[error("No text was found in the PDF. Scanned pages need text recognition first.")]
    NoText,
}

/// Extracts text from a PDF. The parser can panic on malformed files, so the
/// panic is contained here. CPU-heavy: call it from a blocking thread.
pub fn pdf_text(bytes: &[u8]) -> Result<String, IntakeError> {
    if !bytes.starts_with(b"%PDF-") {
        return Err(IntakeError::NotPdf);
    }
    let text = std::panic::catch_unwind(|| pdf_extract::extract_text_from_mem(bytes))
        .map_err(|_| IntakeError::Unreadable("the PDF is damaged".into()))?
        .map_err(|error| IntakeError::Unreadable(error.to_string()))?;
    // PostgreSQL text cannot hold NUL.
    let lines: Vec<_> = text.lines().map(|line| line.replace('\0', "").trim().to_owned()).collect();
    let mut clean = String::new();
    let mut blank = true;
    for line in lines {
        if line.is_empty() && blank {
            continue;
        }
        blank = line.is_empty();
        clean.push_str(&line);
        clean.push('\n');
    }
    let clean: String = clean.trim().chars().take(30_000).collect();
    if clean.is_empty() { Err(IntakeError::NoText) } else { Ok(clean) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_files_that_are_not_usable_pdfs() {
        assert!(matches!(pdf_text(b"hello"), Err(IntakeError::NotPdf)));
        assert!(pdf_text(b"%PDF-1.7 garbage").is_err());
    }
}
