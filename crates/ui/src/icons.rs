//! Icons as strokes. `r` is half the icon's size, `angle` turns it clockwise.

use crate::choosing::Way;
use crate::shape::Shapes;
use crate::theme::Color;
use crate::Point;
use std::f32::consts::{PI, TAU};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Settings,
    AddFolder,
    ShowAll,
    Rescan,
    Close,
    Check,
    Plus,
    Minus,
    Warning,
    /// Removes the last letter.
    Erase,
    Search,
    /// A question mark.
    Help,
    /// A die, for chance.
    Dice,
    /// What there is to be told.
    Bell,
    /// Three dots: what else there is.
    More,
    /// Choose several photos.
    /// How photos are chosen, with a check mark, or a minus if they are taken away.
    Chooser(Way, bool),
    /// Ways to choose: a free line, a rectangle, a brush, whole groups.
    Lasso,
    Area,
    Brush,
    Groups,
    /// Everything is chosen, or what was not chosen.
    All,
    Invert,
    /// Opens what is above, and closes it.
    Down,
    Up,
    Left,
    Right,
    /// Bars of different heights.
    Timeline,
    Play,
    Pause,
    Sound,
    Muted,
    /// By a quarter.
    TurnLeft,
    TurnRight,
    FlipSideways,
    FlipOver,
    /// In random order.
    Shuffle,
    /// A place on a map.
    Pin,
    /// For filters of the search.
    Clock,
    Camera,
    Lens,
    Folder,
    Note,
    Star,
    Tag,
    Person,
    /// Two sheets, one in front of the other.
    Copy,
    /// A sheet on a board with a clip.
    Paste,
    /// Two corners that cut something out.
    Crop,
    /// A needle, for which way is up.
    Compass,
    /// Photos in rows and columns, and in groups.
    Grid,
    Cloud,
    /// Three colors.
    Colors,
    /// For what tells which color is which.
    Key,
    /// Shows something.
    Eye,
}

impl Icon {
    /// What a button with it does, unless that has another name.
    pub fn name(self) -> &'static str {
        match self {
            Self::Settings => "Settings",
            Self::AddFolder => "Add a folder",
            Self::ShowAll => "Show all",
            Self::Rescan => "Look for changes",
            Self::Close => "Close",
            Self::Check => "Yes",
            Self::Plus => "More",
            Self::Minus => "Less",
            Self::Warning => "Problems",
            Self::Erase => "Erase",
            Self::Search => "Search",
            Self::Help => "Help",
            Self::Dice => "Chance",
            Self::Bell => "Notifications",
            Self::More => "More",
            Self::Chooser(..) => "Choose photos",
            Self::Lasso => "Draw around photos",
            Self::Area => "Rectangle",
            Self::Brush => "Brush",
            Self::Groups => "Whole groups",
            Self::All => "Choose all",
            Self::Invert => "Choose the others instead",
            Self::Down => "Further down",
            Self::Up => "Further up",
            Self::Left => "Back",
            Self::Right => "Next",
            Self::Timeline => "Timeline",
            Self::Play => "Play",
            Self::Pause => "Pause",
            Self::Sound => "Sound off",
            Self::Muted => "Sound on",
            Self::TurnLeft => "Turn left",
            Self::TurnRight => "Turn right",
            Self::FlipSideways => "Mirror left and right",
            Self::FlipOver => "Mirror up and down",
            Self::Shuffle => "Random order",
            Self::Pin => "Photos on the map",
            Self::Clock => "Time",
            Self::Camera => "Camera",
            Self::Lens => "Lens",
            Self::Folder => "Folder",
            Self::Note => "Note",
            Self::Star => "Stars",
            Self::Tag => "Tag",
            Self::Person => "People",
            Self::Copy => "Copy the text",
            Self::Paste => "Paste the text",
            Self::Crop => "Crop, turn and colors",
            Self::Compass => "Turn the view back",
            Self::Grid => "Show as a grid",
            Self::Cloud => "Show as a cloud",
            Self::Colors => "Colors",
            Self::Key => "Which color is which group",
            Self::Eye => "Show",
        }
    }
}

pub fn draw(shapes: &mut Shapes, icon: Icon, center: Point, r: f32, angle: f32, color: Color) {
    if let Icon::Chooser(way, _) = icon {
        let shape = match way {
            Way::Around => Some(Icon::Lasso),
            Way::Rectangle => Some(Icon::Area),
            Way::Brush => Some(Icon::Brush),
            Way::Groups => None,
        };
        if let Some(shape) = shape {
            draw(shapes, shape, center, r, angle, color);
        }
    }
    let (sin, cos) = angle.sin_cos();
    let width = (r * 0.2).max(1.2);
    let mut path = |points: &[[f32; 2]]| {
        for pair in points.windows(2) {
            let at = |[x, y]: [f32; 2]| {
                [
                    center[0] + (x * cos - y * sin) * r,
                    center[1] + (x * sin + y * cos) * r,
                ]
            };
            shapes.line(at(pair[0]), at(pair[1]), width, color);
        }
    };
    let arc = |radius: f32, from: f32, to: f32| -> Vec<[f32; 2]> {
        (0..=24)
            .map(|i| from + (to - from) * i as f32 / 24.0)
            .map(|angle| [radius * angle.cos(), radius * angle.sin()])
            .collect()
    };
    match icon {
        Icon::Settings => {
            path(&arc(0.32, 0.0, TAU));
            // Eight teeth: two radii, joined.
            let outline: Vec<[f32; 2]> = (0..=32)
                .map(|i| {
                    let angle = (i as f32 - 0.5) / 32.0 * TAU;
                    let radius = if i % 4 < 2 { 0.98 } else { 0.74 };
                    [radius * angle.cos(), radius * angle.sin()]
                })
                .collect();
            path(&outline);
        }
        Icon::AddFolder => {
            path(&[
                [0.1, 0.72],
                [-0.95, 0.72],
                [-0.95, -0.68],
                [-0.3, -0.68],
                [-0.08, -0.4],
                [0.95, -0.4],
                [0.95, 0.0],
            ]);
            path(&[[0.65, 0.25], [0.65, 0.95]]);
            path(&[[0.3, 0.6], [1.0, 0.6]]);
        }
        Icon::Down => path(&[[-0.8, -0.4], [0.0, 0.4], [0.8, -0.4]]),
        Icon::Up => path(&[[-0.8, 0.4], [0.0, -0.4], [0.8, 0.4]]),
        Icon::Left => path(&[[0.4, -0.8], [-0.4, 0.0], [0.4, 0.8]]),
        Icon::Right => path(&[[-0.4, -0.8], [0.4, 0.0], [-0.4, 0.8]]),
        Icon::Play => path(&[[-0.5, -0.8], [0.8, 0.0], [-0.5, 0.8], [-0.5, -0.8]]),
        Icon::Pause => {
            path(&[[-0.4, -0.75], [-0.4, 0.75]]);
            path(&[[0.4, -0.75], [0.4, 0.75]]);
        }
        Icon::Sound | Icon::Muted => {
            path(&[
                [-0.95, -0.3],
                [-0.55, -0.3],
                [-0.1, -0.75],
                [-0.1, 0.75],
                [-0.55, 0.3],
                [-0.95, 0.3],
                [-0.95, -0.3],
            ]);
            if icon == Icon::Sound {
                for radius in [0.4, 0.8] {
                    let wave = arc(radius, -0.8, 0.8);
                    let wave: Vec<[f32; 2]> = wave.iter().map(|[x, y]| [x + 0.1, *y]).collect();
                    path(&wave);
                }
            } else {
                path(&[[0.3, -0.35], [0.95, 0.35]]);
                path(&[[0.95, -0.35], [0.3, 0.35]]);
            }
        }
        Icon::TurnLeft | Icon::TurnRight => {
            let side = if icon == Icon::TurnRight { 1.0 } else { -1.0 };
            let mirror = |points: Vec<[f32; 2]>| -> Vec<[f32; 2]> {
                points.iter().map(|[x, y]| [x * side, *y]).collect()
            };
            path(&mirror(arc(0.75, -1.1 * PI, -0.12 * PI)));
            path(&mirror(vec![[0.34, -0.42], [0.72, -0.12], [0.98, -0.6]]));
            path(&mirror(vec![
                [-0.45, 0.2],
                [0.45, 0.2],
                [0.45, 0.85],
                [-0.45, 0.85],
                [-0.45, 0.2],
            ]));
        }
        Icon::FlipSideways | Icon::FlipOver => {
            let turned = |points: [[f32; 2]; 4]| {
                points.map(|[x, y]| match icon {
                    Icon::FlipOver => [y, x],
                    _ => [x, y],
                })
            };
            for side in [-1.0, 1.0] {
                path(&turned([
                    [0.28 * side, -0.7],
                    [0.28 * side, 0.7],
                    [0.95 * side, 0.7],
                    [0.28 * side, -0.7],
                ]));
            }
            for y in [-0.8, -0.2, 0.4] {
                path(&turned([[0.0, y], [0.0, y + 0.35], [0.0, y], [0.0, y]])[..2]);
            }
        }
        Icon::Pin => {
            // A circle that ends in a point.
            let mut points: Vec<[f32; 2]> = (0..=10)
                .map(|i| (150.0 + 24.0 * i as f32).to_radians())
                .map(|angle| [0.62 * angle.cos(), 0.62 * angle.sin() - 0.33])
                .collect();
            points.insert(0, [0.0, 0.95]);
            points.push([0.0, 0.95]);
            path(&points);
            path(&[[0.0, -0.34], [0.0, -0.32]]);
        }
        Icon::Clock => {
            path(&arc(0.85, 0.0, TAU));
            path(&[[0.0, -0.5], [0.0, 0.05], [0.4, 0.25]]);
        }
        Icon::Camera => {
            path(&[
                [-0.95, -0.4],
                [-0.45, -0.4],
                [-0.25, -0.7],
                [0.25, -0.7],
                [0.45, -0.4],
                [0.95, -0.4],
                [0.95, 0.7],
                [-0.95, 0.7],
                [-0.95, -0.4],
            ]);
            let circle = arc(0.33, 0.0, TAU);
            path(
                &circle
                    .iter()
                    .map(|[x, y]| [*x, y + 0.13])
                    .collect::<Vec<_>>(),
            );
        }
        Icon::Lens => {
            path(&arc(0.88, 0.0, TAU));
            path(&arc(0.42, 0.0, TAU));
        }
        Icon::Folder => path(&[
            [-0.9, 0.7],
            [-0.9, -0.65],
            [-0.3, -0.65],
            [-0.05, -0.38],
            [0.9, -0.38],
            [0.9, 0.7],
            [-0.9, 0.7],
        ]),
        Icon::Note => {
            for (y, end) in [(-0.55, 0.85), (0.0, 0.85), (0.55, 0.25)] {
                path(&[[-0.85, y], [end, y]]);
            }
        }
        Icon::Copy => {
            path(&[
                [-0.3, -0.3],
                [0.85, -0.3],
                [0.85, 0.9],
                [-0.3, 0.9],
                [-0.3, -0.3],
            ]);
            path(&[
                [-0.6, 0.35],
                [-0.85, 0.35],
                [-0.85, -0.85],
                [0.35, -0.85],
                [0.35, -0.6],
            ]);
        }
        Icon::Paste => {
            path(&[
                [-0.35, -0.7],
                [-0.75, -0.7],
                [-0.75, 0.9],
                [0.75, 0.9],
                [0.75, -0.7],
                [0.35, -0.7],
            ]);
            path(&[
                [-0.35, -0.9],
                [0.35, -0.9],
                [0.35, -0.5],
                [-0.35, -0.5],
                [-0.35, -0.9],
            ]);
            path(&[[-0.35, 0.0], [0.35, 0.0]]);
            path(&[[-0.35, 0.45], [0.35, 0.45]]);
        }
        Icon::Star => {
            let points = (0..=10).map(|i| {
                let radius = if i % 2 == 0 { 0.98 } else { 0.42 };
                let angle = (i as f32 * 36.0 - 90.0).to_radians();
                [radius * angle.cos(), radius * angle.sin()]
            });
            path(&points.collect::<Vec<_>>());
        }
        Icon::Person => {
            let head = arc(0.42, 0.0, TAU);
            path(&head.iter().map(|[x, y]| [*x, y - 0.45]).collect::<Vec<_>>());
            let body = arc(0.85, -PI, 0.0);
            path(&body.iter().map(|[x, y]| [*x, y + 0.9]).collect::<Vec<_>>());
        }
        Icon::Tag => {
            path(&[
                [-0.85, -0.85],
                [0.05, -0.85],
                [0.9, 0.0],
                [0.0, 0.9],
                [-0.85, 0.05],
                [-0.85, -0.85],
            ]);
            path(&[[-0.4, -0.42], [-0.39, -0.42]]);
        }
        Icon::Shuffle => {
            for side in [-1.0, 1.0] {
                path(&[
                    [-0.95, 0.5 * side],
                    [-0.45, 0.5 * side],
                    [0.35, -0.5 * side],
                    [0.95, -0.5 * side],
                ]);
                path(&[
                    [0.62, -0.5 * side - 0.3],
                    [0.95, -0.5 * side],
                    [0.62, -0.5 * side + 0.3],
                ]);
            }
        }
        Icon::Timeline => {
            // A line through time with three moments on it, marked above and below.
            path(&[[-0.95, 0.0], [0.95, 0.0]]);
            for (x, side) in [(-0.6, -1.0), (0.0, 1.0), (0.6, -1.0)] {
                let dot: Vec<[f32; 2]> = arc(0.15, 0.0, TAU)
                    .into_iter()
                    .map(|[dx, dy]| [x + dx, dy])
                    .collect();
                path(&dot);
                path(&[[x, 0.15 * side], [x, 0.7 * side]]);
                path(&[[x - 0.18, 0.7 * side], [x + 0.18, 0.7 * side]]);
            }
        }
        Icon::ShowAll => {
            for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let (x, y) = (x * 0.85, y * 0.85);
                path(&[[x * 0.35, y], [x, y], [x, y * 0.35]]);
            }
            path(&arc(0.18, 0.0, TAU));
        }
        Icon::Rescan => {
            path(&arc(0.78, -0.25 * PI, 1.4 * PI));
            path(&[[0.05, -0.62], [0.58, -0.56], [0.62, -1.0]]);
        }
        Icon::Close => {
            path(&[[-0.65, -0.65], [0.65, 0.65]]);
            path(&[[0.65, -0.65], [-0.65, 0.65]]);
        }
        Icon::Check => path(&[[-0.7, 0.05], [-0.2, 0.55], [0.75, -0.55]]),
        Icon::Plus => {
            path(&[[-0.75, 0.0], [0.75, 0.0]]);
            path(&[[0.0, -0.75], [0.0, 0.75]]);
        }
        Icon::Minus => path(&[[-0.75, 0.0], [0.75, 0.0]]),
        Icon::Erase => {
            path(&[
                [-1.0, 0.0],
                [-0.45, -0.6],
                [1.0, -0.6],
                [1.0, 0.6],
                [-0.45, 0.6],
                [-1.0, 0.0],
            ]);
            path(&[[0.0, -0.25], [0.5, 0.25]]);
            path(&[[0.5, -0.25], [0.0, 0.25]]);
        }
        Icon::Search => {
            let circle = arc(0.6, 0.0, TAU);
            path(
                &circle
                    .iter()
                    .map(|[x, y]| [x - 0.2, y - 0.2])
                    .collect::<Vec<_>>(),
            );
            path(&[[0.24, 0.24], [0.9, 0.9]]);
        }
        Icon::Help => {
            // Over the top, and in to the middle.
            let mut line = arc(0.42, -PI, 0.3 * PI);
            line.iter_mut().for_each(|at| at[1] -= 0.42);
            line.extend([[0.0, 0.12], [0.0, 0.38]]);
            path(&line);
            path(&[[0.0, 0.78], [0.0, 0.84]]);
        }
        Icon::Bell => {
            // The dome, its rim and the clapper below.
            let mut dome = arc(0.55, -PI, 0.0);
            dome.iter_mut().for_each(|at| at[1] -= 0.2);
            dome.insert(0, [-0.8, 0.45]);
            dome.insert(1, [-0.55, 0.2]);
            dome.extend([[0.55, 0.2], [0.8, 0.45], [-0.8, 0.45]]);
            path(&dome);
            path(&[[0.0, -0.75], [0.0, -0.92]]);
            path(
                &arc(0.22, 0.0, PI)
                    .iter()
                    .map(|[x, y]| [*x, y + 0.66])
                    .collect::<Vec<_>>(),
            );
        }
        Icon::More => {
            for x in [-0.6, 0.0, 0.6] {
                path(
                    &arc(0.1, 0.0, TAU)
                        .iter()
                        .map(|[dx, dy]| [x + dx, *dy])
                        .collect::<Vec<_>>(),
                );
            }
        }
        Icon::Dice => {
            path(&[
                [-0.8, -0.8],
                [0.8, -0.8],
                [0.8, 0.8],
                [-0.8, 0.8],
                [-0.8, -0.8],
            ]);
            // Three in a slant.
            for at in [-0.38, 0.0, 0.38] {
                path(&[[at, at - 0.03], [at, at + 0.03]]);
            }
        }
        Icon::Chooser(way, minus) => {
            if way == Way::Groups {
                path(&arc(0.9, 0.0, TAU));
            }
            // Inside of the shape. The brush has its free corner for it.
            let ([x, y], size) = match way {
                Way::Around => ([0.0, -0.15], 0.75),
                Way::Rectangle => ([0.0, 0.0], 1.0),
                Way::Brush => ([-0.5, -0.55], 0.95),
                Way::Groups => ([0.0, 0.0], 1.15),
            };
            let mark: &[[f32; 2]] = match minus {
                true => &[[-0.35, 0.0], [0.35, 0.0]],
                false => &[[-0.36, 0.0], [-0.09, 0.27], [0.37, -0.27]],
            };
            let mark: Vec<_> = mark
                .iter()
                .map(|[u, v]| [x + u * size, y + v * size])
                .collect();
            path(&mark);
        }
        Icon::Lasso => {
            let line = arc(0.8, -0.6 * PI, 1.1 * PI);
            path(
                &line
                    .iter()
                    .map(|[x, y]| [*x, y * 0.7 - 0.15])
                    .collect::<Vec<_>>(),
            );
            path(&[[-0.72, -0.35], [-0.35, 0.3], [-0.6, 0.95]]);
        }
        Icon::Area => {
            // Dashes along four sides.
            for i in 0..4 {
                let turn = |[x, y]: [f32; 2]| match i {
                    0 => [x, y],
                    1 => [-y, x],
                    2 => [-x, -y],
                    _ => [y, -x],
                };
                path(&[[-0.8, -0.35], [-0.8, -0.8], [-0.35, -0.8]].map(turn));
                path(&[[-0.12, -0.8], [0.12, -0.8]].map(turn));
            }
        }
        Icon::Brush => {
            path(&[[0.9, -0.9], [0.05, 0.2]]);
            path(&[[-0.25, -0.1], [0.3, 0.42]]);
            path(&[
                [-0.25, -0.1],
                [-0.65, 0.25],
                [-0.9, 0.9],
                [-0.2, 0.8],
                [0.3, 0.42],
            ]);
        }
        Icon::Groups => {
            path(&arc(0.9, 0.0, TAU));
            for (x, y) in [(-0.35, -0.25), (0.38, -0.2), (0.0, 0.4)] {
                let dot = arc(0.16, 0.0, TAU);
                path(&dot.iter().map(|[u, v]| [u + x, v + y]).collect::<Vec<_>>());
            }
        }
        Icon::All => {
            path(&[
                [-0.85, -0.85],
                [0.85, -0.85],
                [0.85, 0.85],
                [-0.85, 0.85],
                [-0.85, -0.85],
            ]);
            path(&[[-0.45, 0.02], [-0.1, 0.38], [0.48, -0.35]]);
        }
        Icon::Invert => {
            path(&arc(0.85, 0.0, TAU));
            // One half is full.
            for i in 0..5 {
                let x = 0.08 + i as f32 * 0.16;
                let y = (0.85f32.powi(2) - x * x).max(0.0).sqrt() - 0.08;
                path(&[[x, -y], [x, y]]);
            }
        }
        Icon::Crop => {
            path(&[[-0.5, -0.95], [-0.5, 0.5], [0.95, 0.5]]);
            path(&[[-0.95, -0.5], [0.5, -0.5], [0.5, 0.95]]);
        }
        Icon::Compass => {
            path(&arc(0.95, 0.0, TAU));
            path(&[[0.0, 0.6], [0.0, -0.6]]);
            path(&[[-0.32, -0.22], [0.0, -0.6], [0.32, -0.22]]);
        }
        Icon::Grid => {
            for (x, y) in [(-0.5, -0.5), (0.5, -0.5), (-0.5, 0.5), (0.5, 0.5)] {
                let r = 0.34;
                path(&[
                    [x - r, y - r],
                    [x + r, y - r],
                    [x + r, y + r],
                    [x - r, y + r],
                    [x - r, y - r],
                ]);
            }
        }
        Icon::Cloud => {
            for (x, y, r) in [(-0.38, -0.3, 0.52), (0.55, 0.05, 0.36), (-0.2, 0.62, 0.28)] {
                let around = arc(r, 0.0, TAU).into_iter();
                let around: Vec<[f32; 2]> = around.map(|[dx, dy]| [x + dx, y + dy]).collect();
                path(&around);
            }
        }
        Icon::Colors => {
            for (x, y) in [(0.0, -0.42), (-0.42, 0.34), (0.42, 0.34)] {
                let around = arc(0.55, 0.0, TAU).into_iter();
                let around: Vec<[f32; 2]> = around.map(|[dx, dy]| [x + dx, y + dy]).collect();
                path(&around);
            }
        }
        Icon::Key => {
            let head = arc(0.42, 0.0, TAU).into_iter();
            let head: Vec<[f32; 2]> = head.map(|[x, y]| [x - 0.5, y]).collect();
            path(&head);
            path(&[[-0.08, 0.0], [0.95, 0.0], [0.95, 0.42]]);
            path(&[[0.55, 0.0], [0.55, 0.32]]);
        }
        Icon::Eye => {
            let lid = |up: f32| -> Vec<[f32; 2]> {
                let at = |i: i32| i as f32 / 8.0 - 1.0;
                (0..=16)
                    .map(|i| [at(i), up * 0.62 * (1.0 - at(i) * at(i))])
                    .collect()
            };
            path(&lid(1.0));
            path(&lid(-1.0));
            path(&arc(0.26, 0.0, TAU));
        }
        Icon::Warning => {
            path(&[[0.0, -0.85], [0.95, 0.8], [-0.95, 0.8], [0.0, -0.85]]);
            path(&[[0.0, -0.25], [0.0, 0.25]]);
            path(&[[0.0, 0.5], [0.0, 0.55]]);
        }
    }
}
