//! Roving focus / active-descendant navigation helpers shared by lists, menus,
//! selects, radio groups and tabs.

/// Keyboard intent decoded from a key name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavKey {
    Next,
    Prev,
    First,
    Last,
    Activate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Orientation {
    #[default]
    Vertical,
    Horizontal,
    Both,
}

/// Decode a GPUI keystroke key (`"down"`, `"up"`, `"home"`, …) for a group of the
/// given orientation.
pub fn nav_key(key: &str, orientation: Orientation) -> Option<NavKey> {
    let vertical = matches!(orientation, Orientation::Vertical | Orientation::Both);
    let horizontal = matches!(orientation, Orientation::Horizontal | Orientation::Both);
    match key {
        "down" if vertical => Some(NavKey::Next),
        "up" if vertical => Some(NavKey::Prev),
        "right" if horizontal => Some(NavKey::Next),
        "left" if horizontal => Some(NavKey::Prev),
        "home" | "pageup" => Some(NavKey::First),
        "end" | "pagedown" => Some(NavKey::Last),
        "enter" | "space" => Some(NavKey::Activate),
        _ => None,
    }
}

/// Move `current` within `0..len`, skipping indices for which `disabled` is true.
pub fn move_index(
    current: Option<usize>,
    len: usize,
    key: NavKey,
    looping: bool,
    disabled: impl Fn(usize) -> bool,
) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let enabled = |i: usize| !disabled(i);
    match key {
        NavKey::First => (0..len).find(|&i| enabled(i)),
        NavKey::Last => (0..len).rev().find(|&i| enabled(i)),
        NavKey::Next => {
            let start = current.map_or(0, |c| c + 1);
            (start..len)
                .find(|&i| enabled(i))
                .or_else(|| if looping { (0..len).find(|&i| enabled(i)) } else { current })
        }
        NavKey::Prev => match current {
            None => (0..len).rev().find(|&i| enabled(i)),
            Some(c) => (0..c)
                .rev()
                .find(|&i| enabled(i))
                .or_else(|| if looping { (0..len).rev().find(|&i| enabled(i)) } else { Some(c) }),
        },
        NavKey::Activate => current,
    }
}

/// Typeahead: find the next item whose label starts with `query`
/// (case-insensitive), starting after `current`.
pub fn typeahead(labels: &[&str], current: Option<usize>, query: &str) -> Option<usize> {
    if query.is_empty() || labels.is_empty() {
        return None;
    }
    let q = query.to_lowercase();
    let start = current.map_or(0, |c| c + 1);
    (start..labels.len())
        .chain(0..start)
        .find(|&i| labels[i].to_lowercase().starts_with(&q))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_skips_disabled_and_loops() {
        let disabled = |i: usize| i == 1;
        assert_eq!(move_index(Some(0), 3, NavKey::Next, true, disabled), Some(2));
        assert_eq!(move_index(Some(2), 3, NavKey::Next, true, disabled), Some(0));
        assert_eq!(move_index(Some(2), 3, NavKey::Next, false, disabled), Some(2));
    }

    #[test]
    fn prev_from_none_goes_to_last() {
        assert_eq!(move_index(None, 4, NavKey::Prev, true, |_| false), Some(3));
    }

    #[test]
    fn typeahead_wraps() {
        let labels = ["Apple", "Banana", "Blueberry", "Cherry"];
        assert_eq!(typeahead(&labels, Some(1), "b"), Some(2));
        assert_eq!(typeahead(&labels, Some(2), "b"), Some(1));
        assert_eq!(typeahead(&labels, None, "ch"), Some(3));
    }
}
