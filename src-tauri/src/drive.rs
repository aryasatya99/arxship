use crate::storage::{FileSystemItem, LocalStorageBackend, StorageBackend, TrashItem};

/// Drive-level service: owns a storage backend as a trait object and
/// exposes the drive's operations. Today there is exactly one backend
/// (LocalStorageBackend over ~/ARXSHIP-Vault); a versioned/remote
/// backend or a fork of the drive slots in by implementing
/// StorageBackend and being handed to `DriveService::new`.
pub struct DriveService {
    backend: Box<dyn StorageBackend>,
}

impl DriveService {
    pub fn new(backend: Box<dyn StorageBackend>) -> Self {
        Self { backend }
    }

    pub fn local() -> Result<Self, String> {
        Ok(Self::new(Box::new(LocalStorageBackend::new()?)))
    }

    pub fn initialize(&self) -> Result<String, String> {
        self.backend.initialize()
    }

    pub fn list_documents(&self) -> Result<Vec<String>, String> {
        self.backend.list_documents()
    }

    pub fn list_directory(&self, relative_path: &str) -> Result<Vec<FileSystemItem>, String> {
        self.backend.list_directory(relative_path)
    }

    pub fn create_folder(&self, relative_path: &str, name: &str) -> Result<String, String> {
        self.backend.create_folder(relative_path, name)
    }

    pub fn rename(&self, relative_path: &str, new_name: &str) -> Result<String, String> {
        self.backend.rename(relative_path, new_name)
    }

    pub fn move_item(
        &self,
        source_relative_path: &str,
        destination_relative_path: &str,
    ) -> Result<String, String> {
        self.backend
            .move_item(source_relative_path, destination_relative_path)
    }

    pub fn delete_to_trash(&self, relative_path: &str) -> Result<String, String> {
        self.backend.delete_to_trash(relative_path)
    }

    pub fn list_trash(&self) -> Result<Vec<TrashItem>, String> {
        self.backend.list_trash()
    }

    pub fn restore_from_trash(&self, trash_name: &str) -> Result<String, String> {
        self.backend.restore_from_trash(trash_name)
    }

    pub fn search(&self, query: &str) -> Result<Vec<FileSystemItem>, String> {
        self.backend.search(query)
    }

    pub fn metadata(&self, relative_path: &str) -> Result<FileSystemItem, String> {
        self.backend.metadata(relative_path)
    }

    pub fn import_file(
        &self,
        source_path: &str,
        destination_relative_path: &str,
    ) -> Result<String, String> {
        self.backend.import_file(source_path, destination_relative_path)
    }

    pub fn extract_pdf_text(&self, file_name: &str) -> Result<String, String> {
        if !file_name.to_lowercase().ends_with(".pdf") {
            return Err("Only PDF files are supported currently".to_string());
        }

        let bytes = self.backend.read_file_bytes(file_name)?;

        let document = lopdf::Document::load_mem(&bytes)
            .map_err(|e| format!("Failed to open PDF: {}", e))?;

        let pages = document.get_pages();
        let mut output = String::new();

        for (page_number, _) in pages {
            match document.extract_text(&[page_number]) {
                Ok(text) => {
                    output.push_str(&format!("\n\n--- PAGE {} ---\n\n", page_number));
                    output.push_str(&text);
                }
                Err(error) => {
                    output.push_str(&format!(
                        "\n\n--- PAGE {} ---\nExtraction error: {}\n",
                        page_number, error
                    ));
                }
            }
        }

        if output.trim().is_empty() {
            return Err(
                "No text could be extracted. The PDF may be scanned/image-only.".to_string(),
            );
        }

        Ok(output)
    }

    pub fn save_extracted_text(&self, file_name: &str, text: &str) -> Result<String, String> {
        self.backend.write_extracted_text(file_name, text)
    }
}
