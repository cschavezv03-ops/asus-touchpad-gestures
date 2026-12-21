use crate::config::{Config, Slide};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    VolumeUp,
    VolumeDown,
    BrightnessUp,
    BrightnessDown,
    SeekForward,
    SeekBack,
    QuickSettings,
    Notifications,
}

#[derive(Clone, Copy, Debug)]
pub struct Contact {
    pub slot: usize,
    pub tracking_id: i32,
    pub x: f64,
    pub y: f64,
}

impl Contact {
    fn same_finger(self, other: Self) -> bool {
        self.slot == other.slot && self.tracking_id == other.tracking_id
    }
}

pub struct Frame<'a> {
    pub timestamp_ms: u64,
    pub contacts: &'a [Contact],
    pub button_pressed: bool,
}

const MAX_EDGE_DISTANCE_MM: f64 = 20.0;
const CORNER_DISTANCE_MM: f64 = 15.0;
const CORNER_COMPONENT_MM: f64 = 6.0;
const CORNER_TIME_MS: u64 = 700;
const TAP_MOTION_MM: f64 = 3.0;
const TAP_FINGERS: usize = 4;

pub struct Gestures {
    config: Config,
    width: f64,
    edge: f64,
    top: f64,
    state: State,
    last_timestamp_ms: Option<u64>,
}

enum State {
    Idle,
    Contact(Sequence),
    Blocked,
}

struct Sequence {
    started_ms: u64,
    tap: Option<Tap>,
    swipe: Swipe,
}

struct Tap {
    starts: Vec<Contact>,
    previous: Vec<Contact>,
    peak: usize,
}

impl Tap {
    fn new() -> Self {
        Self {
            starts: Vec::with_capacity(TAP_FINGERS),
            previous: Vec::with_capacity(TAP_FINGERS),
            peak: 0,
        }
    }

    fn update(&mut self, contacts: &[Contact]) -> bool {
        if contacts.len() > TAP_FINGERS {
            return false;
        }
        self.peak = self.peak.max(contacts.len());
        for &finger in contacts {
            if self.previous.iter().any(|last| last.same_finger(finger)) {
                let Some(start) = self.starts.iter().find(|start| start.same_finger(finger)) else {
                    return false;
                };
                if (finger.x - start.x).hypot(finger.y - start.y) > TAP_MOTION_MM {
                    return false;
                }
            } else {
                if self.starts.len() == TAP_FINGERS {
                    return false;
                }
                self.starts.push(finger);
            }
        }
        self.previous.clear();
        self.previous.extend_from_slice(contacts);
        true
    }
}

enum Swipe {
    Pending {
        start: Contact,
        vertical: Option<Edge>,
        horizontal: bool,
        corner: bool,
    },
    Active {
        edge: Edge,
        start: Contact,
        last_axis: f64,
        remainder: f64,
    },
    Finished,
}

#[derive(Clone, Copy)]
enum Edge {
    Left,
    Right,
    Top,
}

impl Edge {
    fn slide(self, config: &Config) -> Slide {
        match self {
            Self::Left => config.volume,
            Self::Right => config.brightness,
            Self::Top => config.seek,
        }
    }

    fn distance(self, contact: Contact, width: f64) -> f64 {
        match self {
            Self::Left => contact.x,
            Self::Right => width - contact.x,
            Self::Top => contact.y,
        }
    }

    fn axis(self, contact: Contact) -> f64 {
        match self {
            Self::Left | Self::Right => -contact.y,
            Self::Top => contact.x,
        }
    }

    fn action(self, positive: bool) -> Action {
        match (self, positive) {
            (Self::Left, true) => Action::VolumeUp,
            (Self::Left, false) => Action::VolumeDown,
            (Self::Right, true) => Action::BrightnessUp,
            (Self::Right, false) => Action::BrightnessDown,
            (Self::Top, true) => Action::SeekForward,
            (Self::Top, false) => Action::SeekBack,
        }
    }
}

impl Gestures {
    pub fn new(config: Config, width: f64, height: f64) -> Self {
        Self {
            edge: config.edge_mm.min(8.0).min(width * 0.08),
            top: config.top_mm.min(height * 0.05),
            config,
            width,
            state: State::Idle,
            last_timestamp_ms: None,
        }
    }

    pub fn sync_lost(&mut self) {
        self.state = State::Blocked;
        self.last_timestamp_ms = None;
    }

    pub fn update(&mut self, frame: Frame<'_>) -> Vec<Action> {
        if self
            .last_timestamp_ms
            .replace(frame.timestamp_ms)
            .is_some_and(|last| frame.timestamp_ms < last)
        {
            self.state = State::Blocked;
        }

        let mut actions = Vec::new();
        let previous = std::mem::replace(&mut self.state, State::Idle);
        if frame.button_pressed {
            self.state = State::Blocked;
            return actions;
        }
        if frame.contacts.is_empty() {
            if let State::Contact(sequence) = previous {
                if frame.timestamp_ms - sequence.started_ms <= self.config.notifications.tap_ms
                    && sequence.tap.is_some_and(|tap| tap.peak == TAP_FINGERS)
                {
                    actions.push(Action::Notifications);
                }
            }
            return actions;
        }

        let mut sequence = match previous {
            State::Blocked => {
                self.state = State::Blocked;
                return actions;
            }
            State::Idle => Sequence {
                started_ms: frame.timestamp_ms,
                tap: self.config.notifications.enabled.then(Tap::new),
                swipe: match frame.contacts {
                    [finger] => self.begin_swipe(*finger),
                    _ => Swipe::Finished,
                },
            },
            State::Contact(sequence) => sequence,
        };

        let elapsed = frame.timestamp_ms - sequence.started_ms;
        if elapsed > self.config.notifications.tap_ms
            || sequence
                .tap
                .as_mut()
                .is_some_and(|tap| !tap.update(frame.contacts))
        {
            sequence.tap = None;
        }

        sequence.swipe = match frame.contacts {
            [finger] => self.advance_swipe(sequence.swipe, *finger, elapsed, &mut actions),
            _ => Swipe::Finished,
        };
        self.state = State::Contact(sequence);
        actions
    }

    fn begin_swipe(&self, start: Contact) -> Swipe {
        let right = self.width - start.x;
        let vertical = if start.x <= self.edge {
            Some(Edge::Left)
        } else if right <= self.edge {
            Some(Edge::Right)
        } else {
            None
        };
        let horizontal = start.y <= self.top;
        let corner = self.config.quick_settings.enabled
            && right <= self.config.corner_mm
            && start.y <= self.config.corner_mm
            && (right <= self.edge || horizontal);
        if vertical.is_some() || horizontal || corner {
            Swipe::Pending {
                start,
                vertical,
                horizontal,
                corner,
            }
        } else {
            Swipe::Finished
        }
    }

    fn advance_swipe(
        &self,
        swipe: Swipe,
        finger: Contact,
        elapsed: u64,
        actions: &mut Vec<Action>,
    ) -> Swipe {
        match swipe {
            Swipe::Pending {
                start,
                vertical,
                horizontal,
                corner,
            } if start.same_finger(finger) => {
                let dx = finger.x - start.x;
                let dy = finger.y - start.y;
                let x = dx.abs();
                let y = dy.abs();
                let activation = self.config.activation_mm;

                if x.max(y) >= activation && (x >= 2.0 * y || y >= 2.0 * x) {
                    let edge = if x >= 2.0 * y {
                        horizontal.then_some(Edge::Top)
                    } else {
                        vertical
                    };
                    return match edge {
                        Some(edge) if edge.slide(&self.config).enabled => {
                            let distance = edge.axis(finger) - edge.axis(start);
                            self.step(
                                edge,
                                start,
                                finger,
                                distance - activation.copysign(distance),
                                actions,
                            )
                        }
                        _ => Swipe::Finished,
                    };
                }

                if corner
                    && elapsed < CORNER_TIME_MS
                    && -dx >= CORNER_COMPONENT_MM
                    && dy >= CORNER_COMPONENT_MM
                    && x < 2.0 * y
                    && y < 2.0 * x
                    && x.hypot(y) >= CORNER_DISTANCE_MM
                {
                    actions.push(Action::QuickSettings);
                    return Swipe::Finished;
                }
                Swipe::Pending {
                    start,
                    vertical,
                    horizontal,
                    corner: corner && elapsed < CORNER_TIME_MS,
                }
            }
            Swipe::Active {
                edge,
                start,
                last_axis,
                remainder,
            } if start.same_finger(finger) => self.step(
                edge,
                start,
                finger,
                remainder + (edge.axis(finger) - last_axis),
                actions,
            ),
            _ => Swipe::Finished,
        }
    }

    fn step(
        &self,
        edge: Edge,
        start: Contact,
        finger: Contact,
        distance: f64,
        actions: &mut Vec<Action>,
    ) -> Swipe {
        if edge.distance(finger, self.width) > MAX_EDGE_DISTANCE_MM {
            return Swipe::Finished;
        }
        let slide = edge.slide(&self.config);
        let whole_steps = ((distance.abs() + 1e-9) / slide.step_mm).floor() as usize;
        let count = whole_steps.min(self.config.max_steps_per_frame);
        let action = edge.action((distance > 0.0) != slide.invert);
        actions.extend(std::iter::repeat_n(action, count));

        Swipe::Active {
            edge,
            start,
            last_axis: edge.axis(finger),
            // Discard excess whole steps so a jump cannot create a backlog.
            remainder: (distance.abs() - whole_steps as f64 * slide.step_mm)
                .max(0.0)
                .copysign(distance),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Action::*;

    fn gestures() -> Gestures {
        Gestures::new(Config::default(), 149.0, 97.0)
    }

    fn finger(slot: usize, x: f64, y: f64) -> Contact {
        Contact {
            slot,
            tracking_id: slot as i32 + 10,
            x,
            y,
        }
    }

    fn frame(machine: &mut Gestures, ms: u64, contacts: &[Contact]) -> Vec<Action> {
        machine.update(Frame {
            timestamp_ms: ms,
            contacts,
            button_pressed: false,
        })
    }

    fn one(machine: &mut Gestures, ms: u64, x: f64, y: f64) -> Vec<Action> {
        frame(machine, ms, &[finger(0, x, y)])
    }

    fn quiet(machine: &mut Gestures, samples: &[(u64, f64, f64)]) {
        for &(ms, x, y) in samples {
            assert!(one(machine, ms, x, y).is_empty(), "frame at {ms} ms");
        }
    }

    fn fingers(count: usize) -> Vec<Contact> {
        (0..count)
            .map(|slot| finger(slot, 50.0 + slot as f64 * 8.0, 40.0))
            .collect()
    }

    #[test]
    fn slides_have_distinct_steps_and_directions() {
        for (start, end, expected) in [
            ((4.0, 50.0), (4.0, 39.0), VolumeUp),
            ((4.0, 50.0), (4.0, 61.0), VolumeDown),
            ((145.0, 50.0), (145.0, 39.0), BrightnessUp),
            ((145.0, 50.0), (145.0, 61.0), BrightnessDown),
            ((70.0, 4.0), (88.0, 4.0), SeekForward),
            ((70.0, 4.0), (52.0, 4.0), SeekBack),
        ] {
            let mut machine = gestures();
            quiet(&mut machine, &[(0, start.0, start.1)]);
            assert_eq!(one(&mut machine, 20, end.0, end.1), [expected]);
        }
    }

    #[test]
    fn activation_fractional_steps_and_reversal() {
        let mut machine = gestures();
        quiet(&mut machine, &[(0, 4.0, 50.0), (10, 4.0, 44.5), (20, 4.0, 44.0)]);
        quiet(&mut machine, &[(30, 4.0, 41.25), (40, 4.0, 39.25)]);
        assert_eq!(one(&mut machine, 50, 4.0, 38.75), [VolumeUp]);
        quiet(&mut machine, &[(60, 4.0, 41.0), (70, 4.0, 44.0 - 0.25)]);
        assert_eq!(one(&mut machine, 80, 4.0, 44.25), [VolumeDown]);
    }

    #[test]
    fn clamps_steps_without_delayed_actions() {
        let mut machine = gestures();
        quiet(&mut machine, &[(0, 4.0, 80.0)]);
        assert_eq!(one(&mut machine, 10, 4.0, 11.0), [VolumeUp; 3]);
        quiet(&mut machine, &[(20, 4.0, 11.0), (30, 4.0, 10.0)]);
        assert_eq!(one(&mut machine, 40, 4.0, 9.0), [VolumeUp]);
    }

    #[test]
    fn entering_the_edge_from_the_center_never_reassigns_the_zone() {
        let mut machine = gestures();
        quiet(&mut machine, &[(0, 50.0, 40.0), (10, 2.0, 40.0), (20, 2.0, 10.0)]);
    }

    #[test]
    fn an_edge_tap_and_a_resting_palm_are_silent() {
        let mut machine = gestures();
        quiet(&mut machine, &[(0, 3.0, 40.0), (70, 3.0, 38.0)]);
        assert!(frame(&mut machine, 100, &[]).is_empty());
        quiet(&mut machine, &[(200, 145.0, 2.0), (1500, 144.0, 3.0), (5000, 143.0, 4.0)]);
        assert!(frame(&mut machine, 5500, &[]).is_empty());
    }

    #[test]
    fn an_initial_wrong_axis_cancels_until_release() {
        let mut machine = gestures();
        quiet(&mut machine, &[(0, 3.0, 50.0), (10, 9.0, 50.0), (20, 3.0, 20.0)]);
        assert!(frame(&mut machine, 30, &[]).is_empty());
        quiet(&mut machine, &[(40, 3.0, 50.0), (50, 9.0, 44.0)]);
        assert_eq!(one(&mut machine, 60, 8.5, 39.0), [VolumeUp]);
    }

    #[test]
    fn leaving_the_edge_after_activation_cancels() {
        let mut machine = gestures();
        quiet(&mut machine, &[(0, 3.0, 60.0)]);
        assert_eq!(one(&mut machine, 10, 3.0, 49.0), [VolumeUp]);
        assert_eq!(one(&mut machine, 20, 20.0, 44.0), [VolumeUp]);
        quiet(&mut machine, &[(30, 20.1, 20.0), (40, 3.0, 9.0)]);
    }

    #[test]
    fn zones_are_clamped_and_top_left_uses_the_first_dominant_axis() {
        let mut small = Gestures::new(Config::default(), 50.0, 40.0);
        quiet(&mut small, &[(0, 4.1, 20.0), (10, 4.1, 7.0)]);
        frame(&mut small, 20, &[]);
        quiet(&mut small, &[(30, 15.0, 2.1), (40, 37.0, 2.1)]);
        let mut machine = gestures();
        quiet(&mut machine, &[(0, 4.0, 4.0), (10, 10.0, 10.0)]);
        assert_eq!(one(&mut machine, 20, 6.0, 15.0), [VolumeDown]);
        frame(&mut machine, 30, &[]);
        quiet(&mut machine, &[(40, 4.0, 4.0)]);
        assert_eq!(one(&mut machine, 50, 22.0, 4.0), [SeekForward]);
    }

    #[test]
    fn corner_requires_the_right_diagonal_distance_and_time_and_fires_once() {
        let mut machine = gestures();
        quiet(&mut machine, &[(0, 146.0, 4.0), (100, 136.0, 14.0)]);
        assert_eq!(one(&mut machine, 699, 137.0, 16.0), [QuickSettings]);
        quiet(&mut machine, &[(700, 130.0, 22.0), (710, 120.0, 30.0)]);
        frame(&mut machine, 720, &[]);
        quiet(&mut machine, &[(800, 146.0, 4.0), (1500, 137.0, 16.0)]);
        frame(&mut machine, 1510, &[]);
        quiet(&mut machine, &[(1520, 147.0, 8.0), (1540, 132.5, 0.0)]);
    }

    #[test]
    fn corner_respects_the_union_of_allowed_strips() {
        let config = Config {
            edge_mm: 3.0,
            top_mm: 3.0,
            ..Config::default()
        };
        let mut machine = Gestures::new(config, 149.0, 97.0);
        quiet(&mut machine, &[(0, 144.0, 5.0), (10, 132.0, 17.0)]);
        frame(&mut machine, 20, &[]);
        quiet(&mut machine, &[(30, 147.0, 8.0)]);
        assert_eq!(one(&mut machine, 40, 135.0, 20.0), [QuickSettings]);
        frame(&mut machine, 50, &[]);
        quiet(&mut machine, &[(60, 141.0, 2.0)]);
        assert_eq!(one(&mut machine, 70, 129.0, 14.0), [QuickSettings]);
    }

    #[test]
    fn clear_corner_axes_fall_back_to_brightness_and_seek() {
        let mut machine = gestures();
        quiet(&mut machine, &[(0, 145.0, 4.0)]);
        assert_eq!(one(&mut machine, 50, 145.0, 15.0), [BrightnessDown]);
        frame(&mut machine, 60, &[]);
        quiet(&mut machine, &[(70, 145.0, 4.0)]);
        assert_eq!(one(&mut machine, 80, 127.0, 4.0), [SeekBack]);
    }

    #[test]
    fn second_finger_and_physical_click_cancel_an_existing_swipe() {
        let mut machine = gestures();
        quiet(&mut machine, &[(0, 2.0, 50.0)]);
        assert_eq!(one(&mut machine, 10, 2.0, 39.0), [VolumeUp]);
        assert!(
            frame(
                &mut machine,
                20,
                &[finger(0, 2.0, 32.0), finger(1, 30.0, 40.0)],
            )
            .is_empty()
        );
        quiet(&mut machine, &[(30, 2.0, 20.0)]);
        frame(&mut machine, 40, &[]);
        quiet(&mut machine, &[(50, 2.0, 50.0)]);
        assert!(
            machine
                .update(Frame {
                    timestamp_ms: 60,
                    contacts: &[finger(0, 2.0, 30.0)],
                    button_pressed: true,
                })
                .is_empty()
        );
        quiet(&mut machine, &[(70, 2.0, 20.0)]);
        frame(&mut machine, 80, &[]);
        quiet(&mut machine, &[(90, 2.0, 50.0)]);
        assert_eq!(one(&mut machine, 100, 2.0, 39.0), [VolumeUp]);
    }

    #[test]
    fn two_finger_scroll_and_three_or_four_finger_swipes_are_silent() {
        for count in 2..=4 {
            let mut machine = gestures();
            let mut contacts = fingers(count);
            contacts[0].x = 3.0;
            assert!(frame(&mut machine, 0, &contacts).is_empty());
            for finger in &mut contacts {
                finger.y -= 20.0;
            }
            assert!(frame(&mut machine, 50, &contacts).is_empty());
            assert!(frame(&mut machine, 100, &[]).is_empty());
        }
    }

    #[test]
    fn only_a_four_finger_tap_emits_on_final_release() {
        for count in 1..=5 {
            let mut machine = gestures();
            let contacts = fingers(count);
            for n in 1..=count {
                assert!(frame(&mut machine, n as u64 * 10, &contacts[..n]).is_empty());
            }
            for n in (1..count).rev() {
                let ms = 100 + (count - n) as u64 * 10;
                assert!(frame(&mut machine, ms, &contacts[..n]).is_empty());
            }
            let expected = if count == 4 {
                &[Notifications][..]
            } else {
                &[]
            };
            assert_eq!(frame(&mut machine, 200, &[]), expected);
        }
    }

    #[test]
    fn tap_limits_cover_total_time_motion_click_and_reused_slots() {
        let mut machine = gestures();
        let contacts = fingers(4);
        let mut moved = contacts.clone();
        moved[2].x += 3.0;
        frame(&mut machine, 0, &contacts);
        frame(&mut machine, 80, &moved);
        assert_eq!(frame(&mut machine, 250, &[]), [Notifications]);

        frame(&mut machine, 300, &contacts);
        assert!(frame(&mut machine, 551, &[]).is_empty());

        frame(&mut machine, 600, &contacts);
        moved[2].y += 0.5;
        frame(&mut machine, 650, &moved);
        frame(&mut machine, 660, &contacts);
        assert!(frame(&mut machine, 700, &[]).is_empty());

        frame(&mut machine, 800, &contacts);
        machine.update(Frame {
            timestamp_ms: 850,
            contacts: &contacts,
            button_pressed: true,
        });
        assert!(frame(&mut machine, 900, &[]).is_empty());

        frame(&mut machine, 1000, &contacts);
        let mut replaced = contacts;
        replaced[2].tracking_id += 100;
        frame(&mut machine, 1050, &replaced);
        assert!(frame(&mut machine, 1100, &[]).is_empty());
    }

    #[test]
    fn four_sequential_contacts_with_no_four_finger_peak_do_not_count() {
        let mut machine = gestures();
        let contacts = fingers(4);
        frame(&mut machine, 0, &contacts[..2]);
        frame(&mut machine, 20, &contacts[1..3]);
        frame(&mut machine, 40, &contacts[2..4]);
        assert!(frame(&mut machine, 100, &[]).is_empty());
    }

    #[test]
    fn lost_sync_blocks_slides_and_taps_until_all_fingers_are_up() {
        let mut machine = gestures();
        quiet(&mut machine, &[(0, 3.0, 60.0)]);
        assert_eq!(one(&mut machine, 10, 3.0, 47.0), [VolumeUp]);
        machine.sync_lost();
        quiet(&mut machine, &[(20, 3.0, 30.0)]);
        assert!(frame(&mut machine, 30, &fingers(4)).is_empty());
        assert!(frame(&mut machine, 40, &[]).is_empty());
        frame(&mut machine, 50, &fingers(4));
        assert_eq!(frame(&mut machine, 60, &[]), [Notifications]);
    }

    #[test]
    fn honours_per_gesture_settings_and_slides_can_start_slowly() {
        let mut config = Config::default();
        config.volume.invert = true;
        config.volume.step_mm = 8.0;
        config.brightness.enabled = false;
        config.seek.invert = true;
        config.quick_settings.enabled = false;
        config.notifications.tap_ms = 200;
        let mut machine = Gestures::new(config, 149.0, 97.0);
        quiet(&mut machine, &[(0, 3.0, 60.0), (1000, 3.0, 57.0), (3000, 3.0, 53.0)]);
        assert_eq!(one(&mut machine, 4000, 3.0, 46.0), [VolumeDown]);
        frame(&mut machine, 4100, &[]);
        quiet(&mut machine, &[(4200, 145.0, 4.0), (4300, 133.0, 16.0), (4400, 145.0, 25.0)]);
        frame(&mut machine, 4500, &[]);
        quiet(&mut machine, &[(4600, 145.0, 50.0), (4700, 145.0, 30.0)]);
        frame(&mut machine, 4800, &[]);
        quiet(&mut machine, &[(4900, 70.0, 2.0)]);
        assert_eq!(one(&mut machine, 5000, 88.0, 2.0), [SeekBack]);
        frame(&mut machine, 5100, &[]);
        frame(&mut machine, 5200, &fingers(4));
        assert!(frame(&mut machine, 5401, &[]).is_empty());
    }

    #[test]
    fn disabled_notifications_suppress_a_valid_tap() {
        let mut config = Config::default();
        config.notifications.enabled = false;
        let mut machine = Gestures::new(config, 149.0, 97.0);
        assert!(frame(&mut machine, 0, &fingers(4)).is_empty());
        assert!(frame(&mut machine, 120, &[]).is_empty());
    }

    #[test]
    fn replacing_a_slot_during_a_swipe_does_not_inherit_its_origin() {
        let mut machine = gestures();
        quiet(&mut machine, &[(0, 4.0, 70.0)]);
        assert_eq!(one(&mut machine, 10, 4.0, 59.0), [VolumeUp]);
        let mut replacement = finger(0, 4.0, 15.0);
        replacement.tracking_id += 1;
        assert!(frame(&mut machine, 20, &[replacement]).is_empty());
    }

    #[test]
    fn a_backwards_timestamp_fails_closed() {
        let mut machine = gestures();
        frame(&mut machine, 100, &fingers(4));
        assert!(frame(&mut machine, 90, &[]).is_empty());
    }
}
