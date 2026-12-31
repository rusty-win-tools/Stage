// The private console uses WinUI. The classic compositor and native output
// only need pixel data, geometry and a notification when output status changes.
extern crate self as pulse_ui;
pub mod egui {
    pub use ecolor::Color32;
    pub use emath::{Pos2, Rect, Vec2, pos2, vec2};
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    #[derive(Default, Clone)]
    pub struct Context(Arc<AtomicBool>);
    impl Context {
        pub fn request_repaint(&self) {
            self.0.store(true, Ordering::Release);
        }
        pub fn take_repaint(&self) -> bool {
            self.0.swap(false, Ordering::AcqRel)
        }
    }

    pub struct ColorImage {
        pub size: [usize; 2],
        pub pixels: Vec<Color32>,
    }
    impl ColorImage {
        pub fn new(size: [usize; 2], pixels: Vec<Color32>) -> Self {
            Self { size, pixels }
        }
        pub fn filled(size: [usize; 2], value: Color32) -> Self {
            Self::new(size, vec![value; size[0] * size[1]])
        }
    }
    #[cfg(test)]
    impl std::ops::Index<(usize, usize)> for ColorImage {
        type Output = Color32;
        fn index(&self, (x, y): (usize, usize)) -> &Color32 {
            &self.pixels[y * self.size[0] + x]
        }
    }
}
#[path = r"..\..\..\src\board.rs"]
pub mod board;
#[path = r"..\..\..\src\compose.rs"]
pub mod compose;
#[path = r"..\..\..\src\feed.rs"]
pub mod feed;
#[path = r"..\..\..\src\geometry.rs"]
pub mod geometry;
#[path = r"..\..\..\src\output.rs"]
pub mod output;
#[path = r"..\..\..\src\privacy.rs"]
mod privacy;
pub use privacy::{PrivateWindow, READER_TITLE};
#[path = r"..\..\..\src\program.rs"]
pub mod program;
pub mod source;
#[path = r"..\..\..\src\wgc.rs"]
pub mod wgc;
