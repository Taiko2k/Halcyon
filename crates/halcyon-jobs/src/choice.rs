//! What can be chosen, and set.

/// How things stand with some choices, by their ids.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Picks {
    pub chosen: Option<String>,
    /// They can't be chosen now.
    pub dim: Vec<String>,
    /// Small text at the right of some.
    pub hints: Vec<(String, String)>,
}

/// Something to set on a gizmo: a row in its list, with what can be chosen beside that.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Setting {
    pub id: String,
    pub label: String,
    pub choices: Vec<Choice>,
    pub picks: Picks,
    /// It can't be set now, and this stands in place of what is chosen.
    pub fixed: Option<String>,
    /// A line below it sets it apart from the others.
    pub apart: bool,
}

impl Setting {
    /// What it is set to.
    pub fn value(&self) -> &str {
        let chosen = || self.choices.iter().find(|c| Some(&c.id) == self.picks.chosen.as_ref());
        self.fixed.as_deref().or_else(|| Some(chosen()?.label.as_str())).unwrap_or_default()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub id: String,
    pub label: String,
}
