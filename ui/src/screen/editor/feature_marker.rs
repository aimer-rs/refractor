//! The tickbox in the margin beside a `#[cfg(feature = "...")]`, which has the language server check
//! the code with that feature on.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::rc::Rc;

use aimer::input::input::GutterMarker;
use aimer::svg::SvgDocument;
use aimer::{
    ContextMenu, ContextMenuItem, ContextMenuShape, Icons, ProviderHandle, StateUpdater, Vec2d,
};
use refractor_cargo::features::{FeatureIndex, FeatureState, PackageFeatures};
use refractor_lsp::Lsp;
use refractor_workspace::feature_ticks::CrateFeatures;
use refractor_workspace::notifications::Level;
use refractor_workspace::workspace::Workspace;

use super::context_menu::style;
use crate::components::marker::tinted;
use crate::theme::CodeTheme;

/// What a press of a box does once it is known which feature was meant.
type Press = Rc<dyn Fn(&str)>;

pub(super) struct FeatureMarkers {
    theme: CodeTheme,
    root: PathBuf,
    path: PathBuf,
    index: Rc<FeatureIndex>,
    lsp: Lsp,
    press: Press,
    ticked: SvgDocument,
    unticked: SvgDocument,
    locked: SvgDocument,
}

impl FeatureMarkers {
    /// The boxes of the file at `path`. A press asks for `rebuild` to show the box as it then is, and
    /// opens its menu, if it has one, at `pointer`.
    pub fn new<S: 'static>(
        theme: CodeTheme,
        store: ProviderHandle<Workspace>,
        path: PathBuf,
        rebuild: Rc<RefCell<Option<StateUpdater<S>>>>,
        toggled: fn(&mut S),
    ) -> Self {
        let (root, index, lsp) = {
            let space = store.read();
            (space.root.clone(), space.feature_index(), space.lsp())
        };
        let press: Press = {
            let (root, path, index, lsp) =
                (root.clone(), path.clone(), Rc::clone(&index), lsp.clone());
            Rc::new(move |name| {
                let Some(package) = index.of_file(&root, &path) else {
                    return;
                };
                let mut ticked = lsp.features();
                match toggle(&package, name, &mut ticked) {
                    Ok(()) => {
                        let saved = CrateFeatures::save(&index, &package, &ticked);
                        lsp.set_features(ticked);
                        store.update(|space| {
                            if let Err(error) = saved {
                                space.notify(
                                    Level::Warning,
                                    format!("Could not save the ticked features: {error}"),
                                );
                            }
                            space.touch();
                        });
                        if let Some(updater) = rebuild.borrow().as_ref() {
                            updater.try_set_state(toggled);
                        }
                    }
                    Err(why) => store.update(|space| space.notify(Level::Info, why)),
                }
            })
        };
        Self {
            theme,
            root,
            path,
            index,
            lsp,
            press,
            ticked: tinted(Icons::SQUARE_CHECK, theme.marker),
            unticked: tinted(Icons::SQUARE, theme.marker),
            locked: tinted(Icons::SQUARE_CHECK, theme.muted),
        }
    }

    /// The box beside a line whose `cfg` names the features `names`. There is none where the package
    /// of the file declares none of them: asking for such a feature would fail the whole check.
    pub fn mark(
        &self,
        names: &[String],
        pointer: Rc<std::cell::Cell<Vec2d>>,
    ) -> Option<GutterMarker> {
        let package = self.index.of_file(&self.root, &self.path)?;
        let states = states(&package, names, &self.lsp.features());
        let icon = match Look::of(&states)? {
            Look::Ticked => &self.ticked,
            Look::Unticked => &self.unticked,
            Look::Locked => &self.locked,
        };
        let press = Rc::clone(&self.press);
        let theme = self.theme;
        Some(GutterMarker::new(
            icon.scene().clone(),
            move || match states.as_slice() {
                [(name, _)] => press(name),
                several => show_menu(theme, pointer.get(), several, &press),
            },
        ))
    }
}

/// How a box is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Look {
    /// Every feature of the line is on.
    Ticked,
    Unticked,
    /// Every feature of the line is on, and none of them can be turned off here.
    Locked,
}

impl Look {
    fn of(states: &[(String, FeatureState)]) -> Option<Self> {
        if states.is_empty() {
            None
        } else if states
            .iter()
            .any(|(_, state)| *state == FeatureState::Off)
        {
            Some(Self::Unticked)
        } else if states
            .iter()
            .any(|(_, state)| *state == FeatureState::Ticked)
        {
            Some(Self::Ticked)
        } else {
            Some(Self::Locked)
        }
    }
}

/// The features of `names` that `package` declares, and whether each is on.
fn states(
    package: &PackageFeatures,
    names: &[String],
    ticked: &BTreeSet<String>,
) -> Vec<(String, FeatureState)> {
    names
        .iter()
        .filter(|name| package.declares(name))
        .map(|name| (name.clone(), package.state(name, ticked)))
        .collect()
}

/// Ticks the feature `name` of `package` or unticks it. An error says why it stays on.
fn toggle(
    package: &PackageFeatures,
    name: &str,
    ticked: &mut BTreeSet<String>,
) -> Result<(), String> {
    match package.state(name, ticked) {
        FeatureState::Off => {
            ticked.insert(package.spec(name));
        }
        FeatureState::Ticked => {
            ticked.remove(&package.spec(name));
        }
        FeatureState::ByDefault => return Err(format!("The feature `{name}` is on by default")),
        FeatureState::By(other) => {
            return Err(format!("The feature `{name}` is on because `{other}` is"));
        }
    }
    Ok(())
}

/// Opens the list of the features of a line that names several, at `at`.
fn show_menu(theme: CodeTheme, at: Vec2d, states: &[(String, FeatureState)], press: &Press) {
    let items: Vec<ContextMenuItem> = states
        .iter()
        .map(|(name, state)| {
            let (icon, color) = match state {
                FeatureState::Off => (Icons::SQUARE, theme.marker),
                FeatureState::Ticked => (Icons::SQUARE_CHECK, theme.marker),
                FeatureState::ByDefault | FeatureState::By(_) => (Icons::SQUARE_CHECK, theme.muted),
            };
            let (press, name) = (Rc::clone(press), name.clone());
            ContextMenuItem::new(name.clone())
                .icon(tinted(icon, color).scene().clone())
                .on_select(move || press(&name))
        })
        .collect();
    let _ = ContextMenu::new()
        .shape(ContextMenuShape::List)
        .style(style(theme))
        .at(at)
        .items(items)
        .show();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package() -> PackageFeatures {
        PackageFeatures::parse(
            "[package]\nname='a'\n[features]\ndefault=['d']\nd=[]\nx=['y']\ny=[]\n",
        )
        .expect("a package")
    }

    fn named(names: &[&str]) -> Vec<String> {
        names
            .iter()
            .map(|name| (*name).to_owned())
            .collect()
    }

    fn look(names: &[&str], ticked: &BTreeSet<String>) -> Option<Look> {
        Look::of(&states(&package(), &named(names), ticked))
    }

    #[test]
    fn a_press_ticks_a_feature_and_another_unticks_it() {
        let mut ticked = BTreeSet::new();
        assert_eq!(look(&["x"], &ticked), Some(Look::Unticked));
        assert_eq!(toggle(&package(), "x", &mut ticked), Ok(()));
        assert_eq!(ticked, BTreeSet::from(["a/x".to_owned()]));
        assert_eq!(look(&["x"], &ticked), Some(Look::Ticked));
        assert_eq!(toggle(&package(), "x", &mut ticked), Ok(()));
        assert!(ticked.is_empty());
    }

    #[test]
    fn what_something_else_turns_on_stays_on_and_says_why() {
        let mut ticked = BTreeSet::from(["a/x".to_owned()]);
        assert_eq!(look(&["y"], &ticked), Some(Look::Locked));
        assert_eq!(
            toggle(&package(), "y", &mut ticked),
            Err("The feature `y` is on because `x` is".to_owned())
        );
        assert_eq!(
            toggle(&package(), "d", &mut ticked),
            Err("The feature `d` is on by default".to_owned())
        );
        assert_eq!(
            ticked,
            BTreeSet::from(["a/x".to_owned()]),
            "nothing changed"
        );
    }

    #[test]
    fn a_line_of_several_features_is_ticked_when_all_are_on_and_an_unknown_one_has_no_box() {
        let ticked = BTreeSet::from(["a/x".to_owned()]);
        assert_eq!(look(&["x", "d"], &ticked), Some(Look::Ticked));
        assert_eq!(look(&["x", "d"], &BTreeSet::new()), Some(Look::Unticked));
        assert_eq!(look(&["nope"], &ticked), None);
        assert_eq!(look(&[], &ticked), None);
        assert_eq!(
            look(&["nope", "d"], &ticked),
            Some(Look::Locked),
            "only what is declared counts"
        );
    }
}
