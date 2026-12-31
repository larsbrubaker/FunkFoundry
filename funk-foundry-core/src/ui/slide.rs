//! Sections in motion: one that is dragged is lifted out, the others slide apart to show where it
//! would land, and whatever changes place travels there instead of jumping.

use super::arrange::section;
use crate::song::MAX_SECTIONS;

/// How far the pointer moves before a press becomes a drag.
const SLACK: f64 = 5.0;
/// Let go this far above or below the row, a section returns to where it was.
const AWAY: f64 = 70.0;

type Point = (f64, f64);

struct Lifted {
    from: usize,
    to: usize,
    pressed: Point,
    /// The pointer, from the section's corner.
    grip: Point,
    moved: bool,
}

#[derive(Default)]
pub struct Slide {
    /// Where each section is drawn, by its place in the song.
    places: Vec<Point>,
    lifted: Option<Lifted>,
}

fn slot(i: usize) -> Point {
    let area = section(i);
    (area.x, area.y)
}

impl Slide {
    /// Matches a song that changed some other way, such as by undo.
    pub fn follow(&mut self, count: usize) {
        if self.places.len() != count {
            self.lifted = None;
            self.places.truncate(count);
            (self.places.len()..count).for_each(|i| self.insert(i));
        }
    }

    pub fn place(&self, i: usize) -> Point {
        self.places.get(i).copied().unwrap_or(slot(i))
    }

    /// The section being dragged, and the slot kept free for it.
    pub fn lifted(&self) -> Option<(usize, usize)> {
        let lifted = self.lifted.as_ref().filter(|l| l.moved)?;
        Some((lifted.from, lifted.to))
    }

    /// Where section `i` is heading.
    fn goal(&self, i: usize) -> Point {
        let Some((from, to)) = self.lifted() else {
            return slot(i);
        };
        if i == from {
            return slot(to);
        }
        let without = i - usize::from(i > from);
        slot(without + usize::from(without >= to))
    }

    pub fn press(&mut self, i: usize, at: Point) {
        // Presses are aimed at the slots, even while something still travels to one.
        let place = slot(i);
        self.lifted = Some(Lifted {
            from: i,
            to: i,
            pressed: at,
            grip: (at.0 - place.0, at.1 - place.1),
            moved: false,
        });
    }

    pub fn drag(&mut self, at: Point) {
        let count = self.places.len();
        let Some(lifted) = &mut self.lifted else {
            return;
        };
        let far = (at.0 - lifted.pressed.0).hypot(at.1 - lifted.pressed.1);
        lifted.moved |= far > SLACK;
        if !lifted.moved || lifted.from >= count {
            return;
        }
        let place = (at.0 - lifted.grip.0, at.1 - lifted.grip.1);
        self.places[lifted.from] = place;
        let near = |i: usize| (slot(i).0 - place.0).hypot((slot(i).1 - place.1) * 1.5);
        let nearest = (0..count).min_by(|a, b| near(*a).total_cmp(&near(*b)));
        let (top, bottom) = (slot(0).1, slot(count - 1).1);
        let away = place.1 < top - AWAY || place.1 > bottom + AWAY;
        lifted.to = nearest.filter(|_| !away).unwrap_or(lifted.from);
    }

    /// Lets go, and returns the move to make in the song, if there is one.
    pub fn drop(&mut self) -> Option<(usize, usize)> {
        let moved = self.lifted();
        self.lifted = None;
        let (from, to) = moved.filter(|(from, _)| *from < self.places.len())?;
        let place = self.places.remove(from);
        self.places.insert(to, place);
        (from != to).then_some((from, to))
    }

    /// A new section rises into its place, and those after it make room.
    pub fn insert(&mut self, i: usize) {
        if self.places.len() < MAX_SECTIONS {
            let (x, y) = slot(i);
            self.places.insert(i.min(self.places.len()), (x, y + 60.0));
        }
    }

    pub fn remove(&mut self, i: usize) {
        self.lifted = None;
        if i < self.places.len() {
            self.places.remove(i);
        }
    }

    pub fn advance(&mut self, dt: f32) {
        let share = 1.0 - (-dt as f64 * 13.0).exp();
        let held = self.lifted().map(|(from, _)| from);
        for i in 0..self.places.len() {
            if held == Some(i) {
                continue;
            }
            let (goal, place) = (self.goal(i), &mut self.places[i]);
            place.0 += (goal.0 - place.0) * share;
            place.1 += (goal.1 - place.1) * share;
        }
    }

    pub fn moving(&self) -> bool {
        let far = |i: usize| {
            let (goal, place) = (self.goal(i), self.places[i]);
            (goal.0 - place.0).hypot(goal.1 - place.1) > 0.3
        };
        self.lifted.is_some() || (0..self.places.len()).any(far)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settled(count: usize) -> Slide {
        let mut slide = Slide::default();
        slide.follow(count);
        rest(&mut slide);
        slide
    }

    fn rest(slide: &mut Slide) {
        (0..200).for_each(|_| slide.advance(1.0 / 60.0));
    }

    fn close(a: Point, b: Point) -> bool {
        (a.0 - b.0).hypot(a.1 - b.1) < 0.5
    }

    #[test]
    fn the_others_make_room_and_nothing_jumps_on_landing() {
        let mut slide = settled(4);
        assert!(!slide.moving());
        let grip = section(0).center();
        slide.press(0, grip);
        let over = section(2).center();
        slide.drag(over);
        slide.advance(1.0 / 60.0);
        let on_the_way = slide.place(1).0;
        assert!(
            on_the_way < slot(1).0 && on_the_way > slot(0).0,
            "it travels"
        );
        rest(&mut slide);
        assert!(close(slide.place(1), slot(0)) && close(slide.place(2), slot(1)));
        assert!(close(slide.place(3), slot(3)));
        let before: Vec<Point> = [1, 2, 0, 3].map(|i| slide.place(i)).into();
        assert_eq!(slide.drop(), Some((0, 2)));
        let after: Vec<Point> = (0..4).map(|i| slide.place(i)).collect();
        assert_eq!(before, after);
    }

    #[test]
    fn a_click_or_a_drag_far_away_moves_nothing() {
        let mut slide = settled(3);
        let at = section(1).center();
        slide.press(1, at);
        slide.drag((at.0 + 2.0, at.1));
        assert_eq!(slide.drop(), None);
        slide.press(1, at);
        slide.drag((at.0 + 300.0, at.1 - 300.0));
        assert_eq!(slide.drop(), None);
        rest(&mut slide);
        assert!(!slide.moving());
    }

    #[test]
    fn removing_one_closes_the_gap() {
        let mut slide = settled(3);
        slide.remove(0);
        assert!(close(slide.place(0), slot(1)) && slide.moving());
        rest(&mut slide);
        assert!(close(slide.place(0), slot(0)));
    }
}
