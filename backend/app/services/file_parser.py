from pathlib import Path

from docx import Document as DocxDocument
from pypdf import PdfReader


def extract_text_from_file(
    file_path: str,
    content_type: str,
) -> str:
    path = Path(file_path)

    if content_type == "text/plain" or path.suffix.lower() == ".txt":
        return path.read_text(encoding="utf-8")

    if content_type == "application/pdf" or path.suffix.lower() == ".pdf":
        reader = PdfReader(str(path))

        pages = []

        for page in reader.pages:
            text = page.extract_text() or ""

            if text.strip():
                pages.append(text.strip())

        return "\n\n".join(pages)

    if (
        content_type
        == "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
        or path.suffix.lower() == ".docx"
    ):
        document = DocxDocument(str(path))

        paragraphs = []

        for paragraph in document.paragraphs:
            text = paragraph.text.strip()

            if text:
                paragraphs.append(text)

        return "\n\n".join(paragraphs)

    raise ValueError(
        f"Unsupported file type: {content_type or path.suffix}"
    )
