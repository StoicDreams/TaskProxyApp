//! The kinds of item and the fields each one has, with the question each field's tab asks (as Task Story asks it).

/// What features were before there were none (2026-12-09): a file or tag naming one is read as a problem, and written
/// as one when it's next saved.
pub const LEGACY_FEATURE: &str = "feature";

/// What an item is. A Task Proxy project already is Task Story's Project, so there's no Project kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    /// Something wrong or missing, described from the user's side, never as the fix.
    Problem,
    /// Work that answers a problem, linked to it by the problem's tag.
    Solution,
    /// A small piece of personal work.
    Task,
    /// The read-only record of a solved problem, written by publishing it.
    Story,
}

/// One field of an item: its name (also its `##` heading in the file) and the question its tab asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FieldSpec {
    pub name: &'static str,
    pub question: &'static str,
}

const fn field(name: &'static str, question: &'static str) -> FieldSpec {
    FieldSpec { name, question }
}

const PROBLEM_FIELDS: &[FieldSpec] = &[
    field("Summary", "What is the problem, in a sentence or two?"),
    field("Who", "Who is having this problem?"),
    field("What", "What is happening that shouldn't, or what can't be done?"),
    field("Where", "Where in the software does this problem happen?"),
    field("When", "When does this problem happen?"),
    field("Why", "Why is this a problem for them?"),
    field("How", "How can this problem be replicated?"),
];

const SOLUTION_FIELDS: &[FieldSpec] = &[
    field("Summary", "What does this solution change?"),
    field("Investigation", "What was found while looking into the problem?"),
    field("Testing", "How is this solution tested and checked?"),
    field("Notes", "What else should someone working on this know?"),
];

const TASK_FIELDS: &[FieldSpec] = &[
    field("Summary", "What needs to be done?"),
    field("Notes", "Anything else to remember about it?"),
];

const STORY_FIELDS: &[FieldSpec] = &[
    field("Problem", "What problem was solved?"),
    field("Implemented", "Which solutions were built?"),
    field("Dropped", "Which solutions were dropped?"),
];

impl Kind {
    /// Every kind, in the order the dashboard lists their toggles.
    pub const ALL: [Kind; 4] = [Kind::Problem, Kind::Solution, Kind::Task, Kind::Story];

    /// The name used in files: the front matter's `type`, the file name's prefix and the own tag's prefix.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Problem => "problem",
            Kind::Solution => "solution",
            Kind::Task => "task",
            Kind::Story => "story",
        }
    }

    /// The name shown to people.
    pub fn label(self) -> &'static str {
        match self {
            Kind::Problem => "Problem",
            Kind::Solution => "Solution",
            Kind::Task => "Task",
            Kind::Story => "Story",
        }
    }

    /// The kind a file's `type` names, in any case.
    pub fn from_name(name: &str) -> Option<Kind> {
        let name = name.trim();
        if name.eq_ignore_ascii_case(LEGACY_FEATURE) {
            return Some(Kind::Problem);
        }
        Kind::ALL.into_iter().find(|k| k.name().eq_ignore_ascii_case(name))
    }

    /// This kind's fields, in the order their tabs and sections come.
    pub fn fields(self) -> &'static [FieldSpec] {
        match self {
            Kind::Problem => PROBLEM_FIELDS,
            Kind::Solution => SOLUTION_FIELDS,
            Kind::Task => TASK_FIELDS,
            Kind::Story => STORY_FIELDS,
        }
    }

    /// The field of this kind a heading names, in any case, as this kind spells it.
    pub fn field_named(self, name: &str) -> Option<&'static str> {
        let name = name.trim();
        self.fields()
            .iter()
            .find(|f| f.name.eq_ignore_ascii_case(name))
            .map(|f| f.name)
    }

    /// The question a field's tab asks.
    pub fn question(self, field: &str) -> Option<&'static str> {
        let name = self.field_named(field)?;
        self.fields().iter().find(|f| f.name == name).map(|f| f.question)
    }

    /// Stories are written only by publishing and never edited.
    pub fn is_read_only(self) -> bool {
        self == Kind::Story
    }

    /// What an item of this kind belongs to, by carrying the tag of at least one: a solution a problem, a task a
    /// solution (its problem is that solution's, never tagged on the task).
    pub fn belongs_to(self) -> Option<Kind> {
        match self {
            Kind::Solution => Some(Kind::Problem),
            Kind::Task => Some(Kind::Solution),
            _ => None,
        }
    }

    /// Solutions and tasks always belong to something (see [`Kind::belongs_to`]).
    pub fn needs_link(self) -> bool {
        self.belongs_to().is_some()
    }

    /// Solutions and tasks carry a status; a problem doesn't (where it stands is its solutions'), and a
    /// story is finished.
    pub fn has_status(self) -> bool {
        matches!(self, Kind::Solution | Kind::Task)
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_reads_back_from_its_name() {
        for kind in Kind::ALL {
            assert_eq!(Kind::from_name(kind.name()), Some(kind));
            assert_eq!(Kind::from_name(&kind.label().to_uppercase()), Some(kind));
        }
        assert_eq!(Kind::from_name("project"), None);
    }

    #[test]
    fn every_field_has_a_question_and_names_are_unique_per_kind() {
        for kind in Kind::ALL {
            let fields = kind.fields();
            assert!(!fields.is_empty());
            for (i, f) in fields.iter().enumerate() {
                assert!(f.question.ends_with('?'), "{} {}", kind.name(), f.name);
                assert!(fields[..i].iter().all(|g| !g.name.eq_ignore_ascii_case(f.name)));
            }
        }
        assert_eq!(Kind::Problem.question("who"), Some("Who is having this problem?"));
        assert_eq!(
            Kind::Problem.question("How"),
            Some("How can this problem be replicated?")
        );
        assert_eq!(Kind::Task.question("Who"), None);
        assert_eq!(Kind::Solution.field_named(" testing "), Some("Testing"));
    }
}
