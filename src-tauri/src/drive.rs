use crate::storage::{FileSystemItem, OpenIntent, StorageBackend, StorageError, TrashItem};

/// Drive-level service: owns a storage backend as a trait object and
/// exposes the drive's operations. Today there is exactly one backend
/// (LocalStorageBackend over ~/ARXSHIP-Vault); a versioned/remote
/// backend or a fork of the drive slots in by implementing
/// StorageBackend and being handed to `DriveService::new`.
pub struct DriveService {
    backend: Box<dyn StorageBackend>,
}

#[derive(serde::Serialize)]
pub struct OpenResult {
    pub action: String,
    pub relative_path: String,
}

impl DriveService {
    pub fn new(backend: Box<dyn StorageBackend>) -> Self {
        Self { backend }
    }

    pub fn local() -> Result<Self, StorageError> {
        Ok(Self::new(Box::new(
            crate::storage::LocalStorageBackend::new()?,
        )))
    }

    pub fn initialize(&self) -> Result<String, StorageError> {
        self.backend.initialize()
    }

    pub fn list_documents(&self) -> Result<Vec<String>, StorageError> {
        self.backend.list_documents()
    }

    pub fn list_directory(
        &self,
        location: &str,
        relative_path: &str,
    ) -> Result<Vec<FileSystemItem>, StorageError> {
        self.backend.list_directory(location, relative_path)
    }

    pub fn create_folder(
        &self,
        location: &str,
        relative_path: &str,
        name: &str,
    ) -> Result<String, StorageError> {
        self.backend.create_folder(location, relative_path, name)
    }

    pub fn rename(
        &self,
        location: &str,
        relative_path: &str,
        new_name: &str,
    ) -> Result<String, StorageError> {
        self.backend.rename(location, relative_path, new_name)
    }

    pub fn move_item(
        &self,
        location: &str,
        source_relative_path: &str,
        destination_relative_path: &str,
    ) -> Result<String, StorageError> {
        self.backend
            .move_item(location, source_relative_path, destination_relative_path)
    }

    pub fn delete_to_trash(
        &self,
        location: &str,
        relative_path: &str,
    ) -> Result<String, StorageError> {
        self.backend.delete_to_trash(location, relative_path)
    }

    pub fn list_trash(&self) -> Result<Vec<TrashItem>, StorageError> {
        self.backend.list_trash()
    }

    pub fn restore_from_trash(&self, trash_name: &str) -> Result<String, StorageError> {
        self.backend.restore_from_trash(trash_name)
    }

    pub fn search(&self, location: &str, query: &str) -> Result<Vec<FileSystemItem>, StorageError> {
        self.backend.search(location, query)
    }

    pub fn metadata(
        &self,
        location: &str,
        relative_path: &str,
    ) -> Result<FileSystemItem, StorageError> {
        self.backend.metadata(location, relative_path)
    }

    pub fn import_file(
        &self,
        location: &str,
        source_path: &str,
        destination_relative_path: &str,
    ) -> Result<String, StorageError> {
        self.backend
            .import_file(location, source_path, destination_relative_path)
    }

    /// Directory → navigation, with no OS opener.
    /// File → open the canonical path with the platform default app.
    /// A successfully opened ARXSHIP Drive file is recorded in Recents.
    pub fn open_item(
        &self,
        location: &str,
        relative_path: &str,
    ) -> Result<OpenResult, StorageError> {
        match self.backend.prepare_open(location, relative_path)? {
            OpenIntent::Navigate { relative_path } => Ok(OpenResult {
                action: "navigate".to_string(),
                relative_path,
            }),
            OpenIntent::OpenFile {
                path,
                relative_path,
            } => {
                tauri_plugin_opener::open_path(&path, None::<&str>)
                    .map_err(|_| StorageError::io("Failed to open file"))?;

                let _ = self.backend.note_opened_file(&path);

                Ok(OpenResult {
                    action: "open".to_string(),
                    relative_path,
                })
            }
        }
    }

    pub fn extract_pdf_text(
        &self,
        location: &str,
        file_name: &str,
    ) -> Result<String, StorageError> {
        if !file_name.to_lowercase().ends_with(".pdf") {
            return Err(StorageError::unsupported(
                "Only PDF files are supported currently",
            ));
        }

        let bytes = self.backend.read_file_bytes(location, file_name)?;

        let document = lopdf::Document::load_mem(&bytes)
            .map_err(|_| StorageError::io("Failed to open PDF"))?;

        let pages = document.get_pages();
        let mut output = String::new();

        for (page_number, _) in pages {
            match document.extract_text(&[page_number]) {
                Ok(text) => {
                    output.push_str(&format!("\n\n--- PAGE {page_number} ---\n\n"));
                    output.push_str(&text);
                }
                Err(error) => {
                    output.push_str(&format!(
                        "\n\n--- PAGE {page_number} ---\nExtraction error: {error}\n"
                    ));
                }
            }
        }

        if output.trim().is_empty() {
            return Err(StorageError::unsupported(
                "No text could be extracted. The PDF may be scanned/image-only.",
            ));
        }

        Ok(output)
    }

    pub fn save_extracted_text(
        &self,
        location: &str,
        file_name: &str,
        text: &str,
    ) -> Result<String, StorageError> {
        self.backend.write_extracted_text(location, file_name, text)
    }
}
