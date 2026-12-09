# taskproxy-items

The store behind the built-in Tasks page: Problems, Solutions, Tasks and Stories, one markdown file each (features were dropped on 2026-12-09: a `feature` file or `feature:` tag from before is read as a problem, `kind::LEGACY_FEATURE`). It knows nothing of the app (no `taskproxy` dependency); the app gives it a folder or a backend. The file format, for anyone writing items by hand, is the **Task Items Format** page (`.taskproxy/pages/8ad0f631-2c80-41ee-9b2a-37ce90c1e028.md`); keep that page and `item.rs` in step.

## Modules

- `kind.rs`: `Kind` (`Problem`, `Solution`, `Task`, `Story`; `has_status`, `needs_link`, `is_link_target`), each kind's `fields()` as `FieldSpec { name, question }` (the question each tab asks, as Task Story does), `field_named`, `question`, `is_read_only` (Story).
- `tags.rs`: `slug`, `normalize_tag` (lowercase slugs, `prefix:rest`), `own_tag(kind, name)` (`problem:remote-connections-account`), `Status` (Concept, Planned, In Progress, QA Ready, In Review, Done, Cancelled; `tag()` is `status:in-progress`), `LINK_PREFIXES`, `DEFAULT_QUICK_TAGS` (`bug`, `blocked`), `is_link_tag`, `is_quick_tag`.
- `item.rs`: `Item { id, kind, name, tags, order, created, updated, fields, extra, preamble }`, `to_markdown`, `parse(text, file_name)`, `file_name`/`split_file_name` (`<kind>-<id>.md`). The own tag isn't stored in `tags` (`has_tag` counts it). `add_tag` replaces another status tag; `set_status`; `set_field` tidies (no leading blank lines or trailing space), drops empty fields, keeps the kind's order and refuses names the kind lacks. Unknown front matter keys (`extra`, raw text after the colon) and text before the first field (`preamble`) round trip. A line in a field that reads as `## <one of the kind's fields>` is written with an extra leading `\` and read back without it, so round trips are exact.
- `order.rs`: `key_between(a, b)` (base-62 fractions, never ending in `0`; keys out of order give a key just after `a`), `keys_in_order(n)` (spread evenly, as few digits as hold them).
- `id.rs`: `new_id()` (10 characters of lowercase Crockford base 32, from `getrandom`), `is_valid_id`.
- `backend.rs`: `Backend` (`list`, `read`, `write` (whole), `remove`, `name_for(path)`), `DirBackend` (temp file + rename; refuses names with separators or a leading `.`), `MemoryBackend` (clones share files; `put`/`take` change them underneath; `writes()` logs writes). The app's computer items are an encrypted backend of its own (`services::tasks::EncryptedFiles`).
- `store.rs`: `Store` (see below), `Filter`, `Version` (FNV-1a of a file's text), `Conflict`, `StoreError`, `Reloaded`, `QUICK_TAGS_FILE`.
- `import.rs`: `import_pages(feature_ideas, tasks, review, now)` and `sections(page)`, with the heading rule in the module's docs (`STRUCTURE_HEADINGS`: "Background", "Next group"). Tested against copies of this project's pages in `tests/fixtures/` (refresh them by copying the pages again when the rule changes).

## Store

- `Store::open(dir)` / `Store::with_backend(backend)` read every `<kind>-<id>.md` into memory (entries keyed by file name) and index ids, kinds and tags (own tags included). Files that don't parse are listed by `problems()`.
- Queries: `get`, `version`, `items`, `of_kind`, `list(&Filter)` (kinds and statuses either-or, quick tags and tags all; no kinds means all but Story), `stories(search)`, `tagged(tag)`, `linked_to(id)` (items carrying its own tag), `links_of(id)` (items whose own tag it carries), `solutions_of`, `problems_of`, `tasks_of`, `story_parts`, `story_blockers`, `left_unlinked`, `lacks_link`, `quick_tags`/`set_quick_tags`.
- Writes: `new_item(kind, name, inherit_tags, now)` (unsaved, unique id, last in order; pass `Filter::inherited_tags()`), `save(item)` (base = the store's version) / `save_based_on(item, base)` (an edit keeps the `Version` it started from), `delete`, `move_between(id, above, below)` (only that file), `rename(id, name, now)` (moves its own tag on linked items). A save whose file on disk isn't at `base` returns `StoreError::Conflict` with `mine`, `theirs` and `theirs_version` and writes nothing; saving `mine` again with `theirs_version` keeps it. Saving an unchanged item writes nothing. Stories are refused (`ReadOnly`).
- `reload_changed(paths)` (the project watcher's paths; others are skipped through `Backend::name_for`), `reload_names`, `reload_all`: a file whose hash differs from what was read or written is read again; one gone is dropped.
- `publishable(problem)`, `story_preview(problem, now)`, `publish(problem, now)`: writes the story (Problem's fields as `###`, solutions as `### Name` with `#### Field` under Implemented or Dropped, front matter `problem` and `solutions`), then removes the problem's and solutions' files.

## Tests

`cargo test -p taskproxy-items <name>`. Pure: files only in a temporary folder of their own, randomness only for ids (the order test seeds its own generator).
