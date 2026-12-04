//! The fonts and the type scale of the themes' legends (slice 10t).
//!
//! Console's legends are drawn in a technical (DIN-like) face and Symbiotic's
//! and EG13's in a condensed one, as the Swift app drew them
//! (`themedLabelFont`, ported from symbiotic-design 0.2.3, MIT). GPUI falls
//! back to a code font for a family that isn't installed, so a family is set
//! only after the installed list says it is there; else the window's own
//! font stays. Nothing is bundled.
//!
//! The installed list is read once (`prepare`), and the answer for each
//! theme is kept, so a paint does no font lookup.

use std::cell::RefCell;
use std::collections::HashSet;

use gpui::{FontFeatures, FontWeight, Styled, Window, px};
use vizdaw_app::theme::{Labels, LegendFamily, Theme, TypeStyle, TypeWeight, themes};

use crate::appearance;

/// The technical face: macOS ships DIN Alternate; on Linux D-DIN or Barlow.
const TECHNICAL: [&str; 3] = ["DIN Alternate", "D-DIN", "Barlow"];
/// The condensed face: Avenir Next Condensed ships with macOS; on Linux the
/// first of the others.
const CONDENSED: [&str; 4] = [
    "Avenir Next Condensed",
    "Roboto Condensed",
    "Ubuntu Condensed",
    "Nimbus Sans Narrow",
];

/// One slot per theme, grown to the theme list when an answer is kept.
type Answers = Vec<Option<Option<&'static str>>>;

thread_local! {
    /// The installed families, once read.
    static INSTALLED: RefCell<Option<HashSet<String>>> = const { RefCell::new(None) };
    /// The family each theme took from `INSTALLED`, by index in `themes()`.
    static KEPT: RefCell<Answers> = const { RefCell::new(Vec::new()) };
}

/// The families `t`'s legends try, in order; none for the system font.
fn wanted(t: &Theme) -> &'static [&'static str] {
    if t.styles.legend_family == LegendFamily::Technical {
        &TECHNICAL
    } else if t.styles.labels == Labels::CondensedCaps {
        &CONDENSED
    } else {
        &[]
    }
}

/// The answer kept for theme `index`.
fn kept(index: usize) -> Option<Option<&'static str>> {
    KEPT.with(|k| k.borrow().get(index).copied().flatten())
}

/// Keeps `answer` for theme `index`.
fn keep(index: usize, answer: Option<&'static str>) {
    KEPT.with(|k| {
        let mut k = k.borrow_mut();
        if k.len() <= index {
            k.resize((index + 1).max(themes().len()), None);
        }
        k[index] = Some(answer);
    });
}

/// The first installed family `t`'s legends take; `None`: leave the font alone.
pub fn family(t: &Theme, installed: &dyn Fn(&str) -> bool) -> Option<&'static str> {
    wanted(t).iter().copied().find(|f| installed(f))
}

/// Reads the installed families once, when the current theme first needs
/// one. Called where a mixer renders.
pub fn prepare(window: &Window) {
    if wanted(appearance::current()).is_empty() || INSTALLED.with(|i| i.borrow().is_some()) {
        return;
    }
    let names = window.text_system().all_font_names();
    INSTALLED.with(|i| *i.borrow_mut() = Some(names.into_iter().collect()));
}

/// The family the current theme's legends take now.
pub fn current_family() -> Option<&'static str> {
    let index = appearance::current_index();
    if let Some(kept) = kept(index) {
        return kept;
    }
    let t = &themes()[index];
    if wanted(t).is_empty() {
        return None;
    }
    // Not read yet: leave the font alone and don't keep the answer.
    let answer = INSTALLED.with(|i| {
        i.borrow()
            .as_ref()
            .map(|set| family(t, &|f| set.contains(f)))
    })?;
    keep(index, answer);
    answer
}

/// Tests: the families to take as installed, in place of the text system's.
/// The answers kept so far are dropped.
pub fn set_installed(families: &[&str]) {
    INSTALLED.with(|i| {
        *i.borrow_mut() = Some(families.iter().map(|f| (*f).to_string()).collect());
    });
    KEPT.with(|k| k.borrow_mut().clear());
}

/// GPUI's weight for a type weight.
pub fn weight(w: TypeWeight) -> FontWeight {
    match w {
        TypeWeight::UltraLight => FontWeight::EXTRA_LIGHT,
        TypeWeight::Thin => FontWeight::THIN,
        TypeWeight::Light => FontWeight::LIGHT,
        TypeWeight::Regular => FontWeight::NORMAL,
        TypeWeight::Medium => FontWeight::MEDIUM,
        TypeWeight::Semibold => FontWeight::SEMIBOLD,
        TypeWeight::Bold => FontWeight::BOLD,
        TypeWeight::Heavy => FontWeight::EXTRA_BOLD,
        TypeWeight::Black => FontWeight::BLACK,
    }
}

/// Digits of one width (`tnum`).
pub fn digits_features() -> FontFeatures {
    FontFeatures(std::sync::Arc::new(vec![("tnum".to_string(), 1)]))
}

pub trait Typed: Styled + Sized {
    /// The size and the weight of a step of the type scale.
    fn type_size(self, s: TypeStyle) -> Self {
        self.text_size(px(s.size)).font_weight(weight(s.weight))
    }

    /// [`Typed::type_size`], with `w` in place of the step's weight, and the
    /// current theme's legend family.
    fn legend_type(self, s: TypeStyle, w: Option<FontWeight>) -> Self {
        let this = self.type_size(s);
        let this = match w {
            Some(w) => this.font_weight(w),
            None => this,
        };
        match current_family() {
            Some(f) => this.font_family(f),
            None => this,
        }
    }

    /// Digits of one width.
    fn digits(self) -> Self {
        self.font_features(digits_features())
    }
}

impl<T: Styled> Typed for T {}

#[cfg(test)]
mod tests {
    use super::*;

    /// A theme added to the tokens file past the sixth is kept too, or at
    /// worst asked again; it never indexes past the slots.
    #[test]
    fn a_theme_past_the_sixth_has_a_slot() {
        let past = themes().len() + 1;
        assert_eq!(kept(past), None);
        keep(past, Some("X"));
        assert_eq!(kept(past), Some(Some("X")));
        assert!(KEPT.with(|k| k.borrow().len() >= themes().len()));
        keep(themes().len() - 1, None);
        assert_eq!(kept(themes().len() - 1), Some(None));
        set_installed(&[]);
    }
}
