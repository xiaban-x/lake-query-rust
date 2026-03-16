pub mod csv_ingest;
pub mod json_ingest;

#[cfg(feature = "doc-parse")]
pub mod doc_ingest;

#[cfg(feature = "ocr")]
pub mod ocr_ingest;

#[cfg(feature = "imap")]
pub mod mail_ingest;

pub use csv_ingest::CsvIngester;
pub use json_ingest::JsonIngester;

#[cfg(feature = "doc-parse")]
pub use doc_ingest::DocIngester;

#[cfg(feature = "ocr")]
pub use ocr_ingest::OcrIngester;

#[cfg(feature = "imap")]
pub use mail_ingest::{ImapConfig, MailIngester, ParsedEmail, MailFetchResult};
