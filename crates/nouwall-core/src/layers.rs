//! The order of the windows on the desktop since Windows 11 24H2, the "raised"
//! desktop. Progman then holds everything itself. From top to bottom:
//!
//! 1. `SHELLDLL_DefView`, the icons
//! 2. our wallpapers
//! 3. `WorkerW`, the static wallpaper of Windows
//!
//! Microsoft does not document this. Several open source wallpaper programs
//! describe it the same way.

/// `WS_EX_NOREDIRECTIONBITMAP`: Progman has it when the desktop is raised.
const NO_BITMAP: u32 = 0x0020_0000;

/// What a child window of Progman is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    Icons,
    Ours,
    /// The static wallpaper of Windows.
    Static,
    Other,
}

impl Layer {
    pub fn of(class: &str, ours: &str) -> Layer {
        match class {
            "SHELLDLL_DefView" => Layer::Icons,
            "WorkerW" => Layer::Static,
            _ if class == ours => Layer::Ours,
            _ => Layer::Other,
        }
    }
}

/// Where to put a window among the children of Progman.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place<W> {
    Top,
    /// Right below this one.
    Below(W),
    Bottom,
}

/// Whether the desktop is raised. `children` are those of Progman, `style` is its
/// extended style. Older versions keep the `WorkerW` outside of Progman.
pub fn is_raised<W>(style: u32, children: &[(W, Layer)]) -> bool {
    let has = |layer| children.iter().any(|c| c.1 == layer);
    has(Layer::Static) || (style & NO_BITMAP != 0 && has(Layer::Icons))
}

fn icons<W: Copy>(children: &[(W, Layer)]) -> Option<usize> {
    children.iter().position(|c| c.1 == Layer::Icons)
}

/// Where a new wallpaper window goes. `children` are ordered from top to bottom.
pub fn place<W: Copy>(children: &[(W, Layer)]) -> Place<W> {
    icons(children).map_or(Place::Top, |i| Place::Below(children[i].0))
}

/// What to move, in this order, to get our windows between the icons and the
/// static wallpaper. Empty when everything is right. Ours keep their order.
pub fn repairs<W: Copy>(children: &[(W, Layer)]) -> Vec<(W, Place<W>)> {
    let all = |layer| children.iter().enumerate().filter(move |(_, c)| c.1 == layer).map(|(i, c)| (i, c.0));
    let mut moves = Vec::new();
    let Some((mut lowest, _)) = all(Layer::Ours).last() else { return moves };
    if let Some(i) = icons(children) {
        lowest = lowest.max(i);
        if all(Layer::Ours).any(|(at, _)| at < i) {
            let mut above = children[i].0;
            for (_, w) in all(Layer::Ours) {
                moves.push((w, Place::Below(above)));
                above = w;
            }
        }
    }
    moves.extend(all(Layer::Static).filter(|(at, _)| *at < lowest).map(|(_, w)| (w, Place::Bottom)));
    moves
}

#[cfg(test)]
mod tests {
    use super::*;
    use Layer::*;

    type Children = Vec<(u32, Layer)>;

    /// What Windows does with a move.
    fn carry_out(mut c: Children, moves: &[(u32, Place<u32>)]) -> Children {
        for (window, place) in moves {
            let from = c.iter().position(|w| w.0 == *window).unwrap();
            let moved = c.remove(from);
            let to = match place {
                Place::Top => 0,
                Place::Below(other) => c.iter().position(|w| w.0 == *other).unwrap() + 1,
                Place::Bottom => c.len(),
            };
            c.insert(to, moved);
        }
        c
    }

    fn orders(rest: &[(u32, Layer)]) -> Vec<Children> {
        if rest.is_empty() {
            return vec![Vec::new()];
        }
        let mut out = Vec::new();
        for i in 0..rest.len() {
            let mut left = rest.to_vec();
            let first = left.remove(i);
            out.extend(orders(&left).into_iter().map(|o| [vec![first], o].concat()));
        }
        out
    }

    #[test]
    fn a_new_window_goes_right_below_the_icons() {
        assert_eq!(place(&[(9, Ours), (1, Icons), (2, Static)]), Place::Below(1));
        // Explorer is still starting. This is above the static wallpaper too.
        assert_eq!(place(&[(2, Static)]), Place::Top);
        assert_eq!(place::<u32>(&[]), Place::Top);
    }

    #[test]
    fn the_right_order_is_left_alone() {
        assert_eq!(repairs(&[(1, Icons), (2, Ours), (3, Ours), (4, Static)]), []);
        assert_eq!(repairs(&[(7, Other), (1, Icons), (8, Other), (2, Ours), (9, Other), (4, Static)]), []);
        // Nothing of ours to show.
        assert_eq!(repairs(&[(4, Static), (1, Icons)]), []);
    }

    #[test]
    fn a_new_static_wallpaper_goes_to_the_bottom() {
        assert_eq!(repairs(&[(4, Static), (1, Icons), (2, Ours)]), [(4, Place::Bottom)]);
        assert_eq!(repairs(&[(1, Icons), (4, Static), (2, Ours), (5, Static)]), [(4, Place::Bottom)]);
        assert_eq!(repairs(&[(2, Ours), (4, Static), (1, Icons)]), [(2, Place::Below(1)), (4, Place::Bottom)]);
    }

    #[test]
    fn windows_above_the_icons_go_below_them() {
        assert_eq!(repairs(&[(2, Ours), (1, Icons), (4, Static)]), [(2, Place::Below(1))]);
    }

    #[test]
    fn any_order_is_right_after_one_repair() {
        for start in orders(&[(1, Icons), (2, Ours), (3, Ours), (4, Static), (5, Other)]) {
            let end = carry_out(start.clone(), &repairs(&start));
            let at = |w: u32| end.iter().position(|c| c.0 == w).unwrap();
            assert!(at(1) < at(2).min(at(3)) && at(2).max(at(3)) < at(4), "{start:?} -> {end:?}");
            // While one wallpaper fades into the next, which one is above matters.
            let before = |w: u32| start.iter().position(|c| c.0 == w).unwrap();
            assert_eq!(at(2) < at(3), before(2) < before(3), "{start:?} -> {end:?}");
            assert_eq!(repairs(&end), [], "{start:?} -> {end:?}");
        }
    }

    #[test]
    fn tells_the_two_desktops_apart() {
        assert!(is_raised(NO_BITMAP | 0x80, &[(1, Icons), (4, Static)]));
        // Explorer did not make the WorkerW yet, or does not say.
        assert!(is_raised(NO_BITMAP | 0x80, &[(1, Icons)]));
        assert!(is_raised(0x80, &[(1, Icons), (4, Static)]));
        // Windows 10 and 11 22H2, before and after the icons moved to a WorkerW.
        assert!(!is_raised(0x80, &[(1, Icons)]));
        assert!(!is_raised::<u32>(0x80, &[]));
    }

    #[test]
    fn knows_the_windows_by_their_class() {
        let of = |class| Layer::of(class, "nouwall-host");
        assert_eq!([of("SHELLDLL_DefView"), of("nouwall-host"), of("WorkerW"), of("Something")], [Icons, Ours, Static, Other]);
    }
}
