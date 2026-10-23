# Changelog

Changes in behavior that a person using ARXSHIP can notice. Newest first.

## Unreleased (2026-10-23)

- **A version is saved before every Open.** Before ARXSHIP hands a Drive file to another app, it saves the file as a version (an APFS clone: no extra space until either copy changes), unless the bytes equal the newest version. If that version cannot be saved, the file is **not opened**, with a message saying why: changes made in the other app could not be undone without it. Files up to 4 GB can be versioned this way (32 MB without APFS); Restore works for them too, and moving a large file to Trash no longer fails on its version.
- **Version retention.** Each file keeps at most 50 versions and none older than 30 days. The newest version, restored and merged versions, and versions a fork refers to are never pruned. Settings → Version History shows the rules and the space versions use; opening Settings applies retention to the whole vault.
- **Search matches names only, like Finder.** A query matches an item's own name (its extension included). It no longer matches the names of the folders above it, a path such as `school/notes`, or the words "file" and "folder". Searching "mutual" finds the folder "Mutual Funds", not everything inside it.
- **Ask says which documents it could not read.** When a question's scope holds PDF or DOCX files whose text is not extracted yet, a notice under the answer says how many ("3 documents need text extraction"), with **Extract now** (the usual sandboxed extractor, one file at a time) and then **Ask again**. Nothing names those files in a log.
- **Trash shows items with a hidden name.** An item whose name starts with a dot is listed with a "hidden name" mark. It comes back only under a new name (**Restore As…**, which refuses a name starting with a dot), or can be **Deleted Permanently** after a confirmation. It is never restored under its dot name.
- **Restore can keep both.** When an item's name is already taken where it came from, Restore offers **Keep Both**, which restores it as "name 2.ext" (then "name 3.ext", …). Cancel keeps it in Trash, as before.
- **Quieter app log.** Refusals a person causes and reads on screen (an invalid or taken name, a wrong password, …) are logged as INFO; an ended session or a busy vault as WARN; only real failures as ERROR.
- Names are typed exactly (no macOS autocorrect or capitals in name, path, and search fields); a case-only rename works; a new name cannot start with a dot; the context menu stays inside the window.
