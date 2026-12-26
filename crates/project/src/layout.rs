//! rack fmt's decisions: what becomes of a file, and whether the command passes. They follow the Lean
//! model in formal/RackFormal/Layout.lean: [`decide_layout`] is its decide and [`layout_passes`] its
//! passes. tests/model checks the two against each other; a defect is fixed in the model first.

/// What a formatter gave for a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Given {
    /// It cannot lay the file out, or the toolchain has no formatter for it.
    Nothing,
    /// The file as it is.
    Same,
    /// Another text.
    Other,
}

/// What rack knows of a file once the formatter is done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LayoutFacts {
    pub given: Given,
    /// Only whether the files are laid out is asked.
    pub check: bool,
    /// The file still holds what the formatter was given.
    pub as_read: bool,
}

/// What becomes of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutAction {
    /// It is laid out already.
    Leave,
    /// Write the text that the formatter gave.
    Write,
    /// Name it as not laid out.
    Name,
    /// Name it as one that could not be laid out, with why; it stays as it is.
    Refuse,
    /// Name it as one that changed meanwhile; it stays as it is.
    Moved,
}

/// The model's decide: a file is written only when it was asked for, the formatter gave it another
/// text, and it still holds what that text was made from.
pub fn decide_layout(f: LayoutFacts) -> LayoutAction {
    match f.given {
        Given::Nothing => LayoutAction::Refuse,
        Given::Same => LayoutAction::Leave,
        Given::Other if f.check => LayoutAction::Name,
        Given::Other if f.as_read => LayoutAction::Write,
        Given::Other => LayoutAction::Moved,
    }
}

/// The model's passes: every file is laid out now.
pub fn layout_passes(actions: &[LayoutAction]) -> bool {
    actions.iter().all(|a| matches!(a, LayoutAction::Leave | LayoutAction::Write))
}
