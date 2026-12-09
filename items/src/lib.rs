//! Task Proxy's items: Features, Problems, Solutions, Tasks and Stories, each a markdown file with front matter.
//!
//! - [`Item`] is one item and its file format ([`Item::to_markdown`], [`Item::parse`]).
//! - [`Store`] reads every item of a [`Backend`] into memory, answers the dashboard's queries, and writes only the file
//!   of an item that changed, refusing to overwrite one changed on disk ([`Conflict`]).
//! - [`key_between`] gives sort keys between neighbours, so moving an item changes only its file.
//! - [`import_pages`] turns a project's Feature Ideas, Tasks and Review pages into items.
//!
//! The format is documented for agents on the Task Items Format page (`.taskproxy/pages/`) and in this crate's README.

mod backend;
mod id;
mod import;
mod item;
mod kind;
mod order;
mod store;
mod tags;

pub use backend::{Backend, DirBackend, MemoryBackend};
pub use id::{ID_LEN, is_valid_id, new_id};
pub use import::{STRUCTURE_HEADINGS, Section, import_pages, sections};
pub use item::{Item, ParseError, file_name, split_file_name};
pub use kind::{FieldSpec, Kind};
pub use order::{key_between, keys_in_order};
pub use store::{Conflict, Filter, QUICK_TAGS_FILE, Reloaded, Store, StoreError, StoryBlocker, Version};
pub use tags::{DEFAULT_QUICK_TAGS, LINK_PREFIXES, Status, is_link_tag, is_quick_tag, normalize_tag, own_tag, slug};
