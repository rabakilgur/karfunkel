//! Keeps the player here and the TV in step.
//!
//! The player goes on without picture and sound while the TV plays, so everything that moves, pauses or changes it still works. What the user changes here goes to the TV, and what the TV does by itself comes back.

use std::time::{Duration, Instant};

use super::{Phase, Status};

/// A step of the position by more than this, besides the time that has passed, is a jump. Smaller than any key's, larger than what a busy computer causes.
const JUMP: f64 = 0.7;
/// How far both may be apart. Some TVs only tell whole seconds, and only once a second.
const APART: f64 = 1.5;
/// How close to a wanted position a TV has to get, as it may only start at certain pictures.
const NEAR: f64 = 4.;
/// How long a TV may take for something before what it says counts again.
const TV_PATIENCE: Duration = Duration::from_secs(4);
const JUMP_PATIENCE: Duration = Duration::from_secs(10);
/// How long it may take until a TV jumps to a passage, as the server has to read the subtitles first.
const PASSAGE_PATIENCE: Duration = Duration::from_secs(60);
/// The same for the player here.
const HERE_PATIENCE: Duration = Duration::from_secs(2);
/// The player waits this long before the end for the TV to finish, as going on to the next file would cut it off.
const LAST: f64 = 1.5;

/// What the TV is to do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Order {
    Play,
    Pause,
    Seek(f64),
    /// In percent.
    Volume(f64),
    Mute(bool),
}

/// What has to happen for both to be in step again.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Tv(Order),
    Here(Order),
    /// The player here has to wait for the TV, or need not any more.
    Hold(bool),
    /// The TV has come to the end, and so should the player here.
    Finish,
    /// The TV has finished, but the user wants to see more.
    Again,
}

/// What the player here says.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Here {
    pub time: f64,
    pub length: Option<f64>,
    /// As the user sees it, so not while it only waits for the TV.
    pub paused: bool,
    /// It stands still, for whatever reason.
    pub still: bool,
    pub ended: bool,
    pub volume: f64,
    pub muted: bool,
}

/// For one source on one TV.
pub struct Follower {
    last: Option<(Here, Instant)>,
    paused: Both<bool>,
    volume: Both<f64>,
    muted: Both<bool>,
    /// The user has jumped, and may still be jumping.
    jumped: bool,
    /// Where the TV or the player here is on its way to, and until when that may take.
    tv_jumps: Option<(f64, Instant)>,
    here_jumps: Option<(f64, Instant)>,
    held: bool,
    /// Since when the player here waits for the TV to finish.
    waits: Option<Instant>,
    finished: bool,
}

impl Follower {
    /// The player here has to wait from the start. `paused` is how the TV was told to start.
    pub fn new(paused: bool) -> Self {
        Self {
            last: None,
            paused: Both { agreed: Some(paused), changing: None },
            volume: Both::default(),
            muted: Both::default(),
            jumped: false,
            tv_jumps: None,
            here_jumps: None,
            held: true,
            waits: None,
            finished: false,
        }
    }

    /// The player here has jumped to a passage, and the TV gets there together with its subtitles, without another order.
    pub fn starts_passage(&mut self, time: f64, now: Instant) {
        (self.last, self.jumped, self.tv_jumps) = (None, false, Some((time, now + PASSAGE_PATIENCE)));
    }

    /// Compares both. To be called a few times a second.
    pub fn step(&mut self, here: Here, tv: &Status, now: Instant) -> Vec<Action> {
        let mut actions = Vec::new();
        self.follow_position(here, tv, now, &mut actions);

        let paused = match tv.phase {
            Phase::Playing => Some(false),
            Phase::Paused => Some(true),
            _ => None,
        };
        let same = |a: &bool, b: &bool| a == b;
        // Before it has started and after it has ended, the TV would ignore this.
        if !matches!(tv.phase, Phase::Loading | Phase::Finished) {
            let order = |paused| if paused { Order::Pause } else { Order::Play };
            actions.extend(self.paused.step(here.paused, paused, same, now).map(|change| change.map(order)));
        }
        let close = |a: &f64, b: &f64| (a - b).abs() < 1.;
        actions.extend(self.volume.step(here.volume, tv.volume, close, now).map(|change| change.map(Order::Volume)));
        actions.extend(self.muted.step(here.muted, tv.muted, same, now).map(|change| change.map(Order::Mute)));
        actions
    }

    fn follow_position(&mut self, here: Here, tv: &Status, now: Instant, actions: &mut Vec<Action>) {
        let jumps = self.last.replace((here, now)).is_some_and(|(before, at)| {
            let passed = now.saturating_duration_since(at).as_secs_f64();
            let expected = if before.still { 0. } else { passed };
            // After a longer pause, such as the computer's sleep, nothing can be said.
            passed < 3. && !(-JUMP..=expected.max(JUMP)).contains(&(here.time - before.time))
        });
        if jumps {
            match self.here_jumps {
                Some((target, _)) if (here.time - target).abs() < APART => self.here_jumps = None,
                _ => (self.jumped, self.here_jumps) = (true, None),
            }
        } else if self.jumped && tv.phase == Phase::Finished {
            self.jumped = false;
            return actions.push(Action::Again);
        } else if self.jumped && tv.phase != Phase::Loading {
            self.jumped = false;
            self.tv_jumps = Some((here.time, now + JUMP_PATIENCE));
            actions.push(Action::Tv(Order::Seek(here.time)));
        }

        if tv.phase == Phase::Finished {
            self.hold(false, actions);
            if !self.finished && !self.jumped {
                self.finished = true;
                if !here.ended {
                    self.here_jumps = here.length.map(|length| (length, now + HERE_PATIENCE));
                    actions.push(Action::Finish);
                }
            }
            return;
        }

        let there = tv.time_at(now);
        let runs = matches!(tv.phase, Phase::Playing | Phase::Paused);
        if self.tv_jumps.is_some_and(|(target, until)| runs && (there - target).abs() < NEAR || now > until) {
            self.tv_jumps = None;
        }
        self.here_jumps = self.here_jumps.filter(|(_, until)| now <= *until);
        let settled = runs && self.tv_jumps.is_none() && !self.jumped;
        let nearly_over = here.length.is_some_and(|length| here.time > length - LAST) && tv.phase == Phase::Playing;
        // A TV that never says that it has finished must not hold up the rest.
        let waits = nearly_over && now.duration_since(*self.waits.get_or_insert(now)) < TV_PATIENCE;
        if !nearly_over {
            self.waits = None;
        }
        self.hold(!settled || waits, actions);
        if settled && self.here_jumps.is_none() && !nearly_over && (there - here.time).abs() > APART {
            self.here_jumps = Some((there, now + HERE_PATIENCE));
            actions.push(Action::Here(Order::Seek(there)));
        }
    }

    fn hold(&mut self, held: bool, actions: &mut Vec<Action>) {
        if std::mem::replace(&mut self.held, held) != held {
            actions.push(Action::Hold(held));
        }
    }
}

/// Something that can change here and at the TV.
struct Both<T> {
    /// What both should have. `None` until the TV has said what it has, which counts at first.
    agreed: Option<T>,
    /// Who has been told to change, and until when that may take.
    changing: Option<(Side, Instant)>,
}

impl<T> Default for Both<T> {
    fn default() -> Self {
        Self { agreed: None, changing: None }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Here,
    Tv,
}

/// The new value for one side.
enum Change<T> {
    Here(T),
    Tv(T),
}

impl<T> Change<T> {
    fn map(self, order: impl Fn(T) -> Order) -> Action {
        match self {
            Self::Here(value) => Action::Here(order(value)),
            Self::Tv(value) => Action::Tv(order(value)),
        }
    }
}

impl<T: Copy> Both<T> {
    /// `there` is `None` while the TV does not say.
    fn step(&mut self, here: T, there: Option<T>, same: fn(&T, &T) -> bool, now: Instant) -> Option<Change<T>> {
        let Some(agreed) = &self.agreed else {
            let there = there?;
            self.agreed = Some(there);
            if same(&here, &there) {
                return None;
            }
            self.changing = Some((Side::Here, now + HERE_PATIENCE));
            return Some(Change::Here(there));
        };
        let is_agreed = match self.changing {
            Some((Side::Here, _)) => same(&here, agreed),
            Some((Side::Tv, _)) => there.is_some_and(|there| same(&there, agreed)),
            None => true,
        };
        if is_agreed || self.changing.is_some_and(|(_, until)| now > until) {
            self.changing = None;
        }
        if !same(&here, agreed) {
            if matches!(self.changing, Some((Side::Here, _))) {
                return None;
            }
            self.agreed = Some(here);
            self.changing = Some((Side::Tv, now + TV_PATIENCE));
            return Some(Change::Tv(here));
        }
        let there = there.filter(|there| !same(there, agreed) && self.changing.is_none())?;
        self.agreed = Some(there);
        self.changing = Some((Side::Here, now + HERE_PATIENCE));
        Some(Change::Here(there))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TICK: Duration = Duration::from_millis(250);

    /// A player and a TV that do what they are told, the TV with some delay.
    struct Room {
        follower: Follower,
        now: Instant,
        here: Here,
        held: bool,
        tv: Status,
        /// What the TV will do, and when.
        later: Vec<(Instant, Order)>,
        length: f64,
        log: Vec<Action>,
    }

    impl Room {
        fn new() -> Self {
            let now = Instant::now();
            let here = Here {
                time: 100.,
                length: Some(1000.),
                paused: false,
                still: false,
                ended: false,
                volume: 80.,
                muted: false,
            };
            let tv = Status { phase: Phase::Playing, time: 100., at: now, volume: Some(30.), muted: Some(false) };
            let follower = Follower::new(false);
            let mut room =
                Self { follower, now, here, held: true, tv, later: Vec::new(), length: 1000., log: Vec::new() };
            room.run(2.);
            assert_eq!(std::mem::take(&mut room.log), [Action::Hold(false), Action::Here(Order::Volume(30.))]);
            room
        }

        fn tv_does(&mut self, order: Order) {
            self.tv.time = self.tv.time_at(self.now);
            self.tv.at = self.now;
            match order {
                Order::Play => self.tv.phase = Phase::Playing,
                Order::Pause => self.tv.phase = Phase::Paused,
                Order::Seek(time) => self.tv.time = time,
                Order::Volume(volume) => self.tv.volume = Some(volume),
                Order::Mute(muted) => self.tv.muted = Some(muted),
            }
        }

        fn here_does(&mut self, order: Order) {
            match order {
                Order::Play => self.here.paused = false,
                Order::Pause => self.here.paused = true,
                Order::Seek(time) => (self.here.time, self.here.ended) = (time, false),
                Order::Volume(volume) => self.here.volume = volume,
                Order::Mute(muted) => self.here.muted = muted,
            }
        }

        fn run(&mut self, seconds: f64) {
            for _ in 0..(seconds / TICK.as_secs_f64()) as usize {
                self.here.still = self.here.paused || self.held || self.here.ended;
                if !self.here.still {
                    self.here.time = (self.here.time + TICK.as_secs_f64()).min(self.length);
                    self.here.ended = self.here.time == self.length;
                }
                self.now += TICK;
                while let Some(index) = self.later.iter().position(|(at, _)| *at <= self.now) {
                    let order = self.later.remove(index).1;
                    self.tv_does(order);
                }
                if self.tv.phase == Phase::Playing && self.tv.time_at(self.now) >= self.length {
                    (self.tv.phase, self.tv.time) = (Phase::Finished, self.length);
                }
                for action in self.follower.step(self.here, &self.tv, self.now) {
                    self.log.push(action);
                    match action {
                        Action::Tv(order) => self.later.push((self.now + Duration::from_secs(1), order)),
                        Action::Here(order) => self.here_does(order),
                        Action::Hold(held) => self.held = held,
                        Action::Finish => (self.here.time, self.here.ended) = (self.length, true),
                        Action::Again => {}
                    }
                }
            }
        }

        /// What has happened since the last time, without the waiting.
        fn orders(&mut self) -> Vec<Action> {
            self.log.drain(..).filter(|action| !matches!(action, Action::Hold(_))).collect()
        }

        fn apart(&self) -> f64 {
            (self.here.time - self.tv.time_at(self.now)).abs()
        }
    }

    #[test]
    fn nothing_happens_while_both_agree() {
        let mut room = Room::new();
        room.run(300.);
        assert_eq!(room.log, []);
    }

    #[test]
    fn what_the_user_does_here_reaches_the_tv_once() {
        let mut room = Room::new();
        for (order, there) in [
            (Order::Pause, Order::Pause),
            (Order::Play, Order::Play),
            (Order::Volume(55.), Order::Volume(55.)),
            (Order::Mute(true), Order::Mute(true)),
        ] {
            room.here_does(order);
            room.run(10.);
            assert_eq!(room.orders(), [Action::Tv(there)]);
        }
        assert_eq!((room.tv.volume, room.tv.muted), (Some(55.), Some(true)));
    }

    #[test]
    fn what_happens_at_the_tv_shows_here() {
        let mut room = Room::new();
        for order in [Order::Pause, Order::Play, Order::Volume(12.), Order::Mute(true)] {
            room.tv_does(order);
            room.run(10.);
            assert_eq!(room.orders(), [Action::Here(order)], "{order:?}");
        }
        room.tv_does(Order::Seek(500.));
        room.run(10.);
        assert!(matches!(room.orders()[..], [Action::Here(Order::Seek(time))] if (time - 500.).abs() < 1.));
        assert!(room.apart() < APART);
    }

    #[test]
    fn jumps_reach_the_tv_when_they_are_over() {
        let mut room = Room::new();
        // Dragging along the seek bar jumps again and again.
        for time in [300., 320., 310., 340.] {
            room.here_does(Order::Seek(time));
            room.run(0.25);
        }
        room.run(20.);
        assert!(matches!(room.orders()[..], [Action::Tv(Order::Seek(time))] if (time - 340.).abs() < 1.));
        assert!(room.apart() < APART && !room.held);
        // So do small ones and those while it is paused.
        for (paused, by) in [(false, 1.), (false, -1.), (true, 1.), (true, -5.)] {
            room.here_does(if paused { Order::Pause } else { Order::Play });
            room.run(5.);
            room.orders();
            room.here_does(Order::Seek(room.here.time + by));
            room.run(10.);
            assert!(matches!(room.orders()[..], [Action::Tv(Order::Seek(_))]), "{paused} {by}");
        }
    }

    #[test]
    fn a_passage_needs_no_order() {
        let mut room = Room::new();
        let target = room.here.time - 8.;
        room.here_does(Order::Seek(target));
        room.follower.starts_passage(target, room.now);
        // The server may have to read the subtitles first.
        room.run(30.);
        assert!(room.held && room.orders().is_empty());
        room.tv_does(Order::Seek(target));
        room.run(5.);
        assert!(!room.held && room.orders().is_empty() && room.apart() < APART);
    }

    #[test]
    fn waits_while_the_tv_waits() {
        let mut room = Room::new();
        (room.tv.time, room.tv.phase) = (room.tv.time_at(room.now), Phase::Buffering);
        room.run(30.);
        assert!(room.held && room.apart() < APART);
        // The user can still pause and jump.
        room.here_does(Order::Seek(700.));
        room.run(3.);
        assert!(matches!(room.orders()[..], [Action::Tv(Order::Seek(700.))]));
        room.tv_does(Order::Play);
        room.run(5.);
        assert!(!room.held && room.apart() < APART);
        assert_eq!(room.orders(), []);
    }

    #[test]
    fn slow_steps_are_no_jumps() {
        let mut room = Room::new();
        // The player here stands still for a while, for example because of a slow drive.
        for _ in 0..8 {
            room.now += TICK;
            let actions = room.follower.step(room.here, &room.tv, room.now);
            for action in &actions {
                assert!(!matches!(action, Action::Tv(_)), "{action:?}");
                if let Action::Here(order) = action {
                    room.here_does(*order);
                }
            }
        }
        // The window was busy, or the computer asleep.
        for pause in [1., 2.5, 3600.] {
            room.now += Duration::from_secs_f64(pause);
            room.here.time += if pause < 60. { pause } else { 0. };
            assert!(!room.follower.step(room.here, &room.tv, room.now).iter().any(|a| matches!(a, Action::Tv(_))));
        }
    }

    #[test]
    fn the_end_is_the_tvs() {
        let mut room = Room::new();
        // The player here is a second ahead.
        room.here_does(Order::Seek(990.));
        room.tv_does(Order::Seek(989.));
        room.follower.last = None;
        room.run(9.);
        assert!(!room.here.ended && room.held, "the TV still shows the last second");
        room.run(10.);
        assert!(room.here.ended);
        assert_eq!(room.orders(), [Action::Finish]);
        room.run(60.);
        assert_eq!(room.log, []);
        room.here_does(Order::Seek(0.));
        room.run(5.);
        assert_eq!(room.orders(), [Action::Again]);
    }

    #[test]
    fn a_tv_without_an_end_does_not_hold_up_the_next_file() {
        let mut room = Room::new();
        room.length = 101.;
        room.here.length = Some(101.);
        room.tv.phase = Phase::Playing;
        room.here_does(Order::Seek(100.));
        (room.tv.time, room.tv.at) = (100., room.now + Duration::from_secs(3600));
        room.follower.last = None;
        room.run(10.);
        assert!(room.here.ended);
    }
}
