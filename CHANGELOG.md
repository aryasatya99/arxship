# Changelog

Changes in behavior that a person using ARXSHIP can notice. Newest first.

## Unreleased (2026-10-23)

- **Search matches names only, like Finder.** A query matches an item's own name (its extension included). It no longer matches the names of the folders above it, a path such as `school/notes`, or the words "file" and "folder". Searching "mutual" finds the folder "Mutual Funds", not everything inside it.
- **Ask says which documents it could not read.** When a question's scope holds PDF or DOCX files whose text is not extracted yet, a notice under the answer says how many ("3 documents need text extraction"), with **Extract now** (the usual sandboxed extractor, one file at a time) and then **Ask again**. Nothing names those files in a log.
- **Trash shows items with a hidden name.** An item whose name starts with a dot is listed with a "hidden name" mark. It comes back only under a new name (**Restore As…**, which refuses a name starting with a dot), or can be **Deleted Permanently** after a confirmation. It is never restored under its dot name.
- **Restore can keep both.** When an item's name is already taken where it came from, Restore offers **Keep Both**, which restores it as "name 2.ext" (then "name 3.ext", …). Cancel keeps it in Trash, as before.
- **Quieter app log.** Refusals a person causes and reads on screen (an invalid or taken name, a wrong password, …) are logged as INFO; an ended session or a busy vault as WARN; only real failures as ERROR.
- Names are typed exactly (no macOS autocorrect or capitals in name, path, and search fields); a case-only rename works; a new name cannot start with a dot; the context menu stays inside the window.
