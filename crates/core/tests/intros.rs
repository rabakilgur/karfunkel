//! Intros of made-up episodes, encoded and read with the bundled ffmpeg.

use std::{f32::consts::TAU, fs, ops::Range, path::PathBuf, sync::atomic::AtomicBool};

use karfunkel_core::{ffmpeg, intros};

const RATE: usize = 16000;

/// Numbers that look random and are the same every time.
struct Dice(u32);

impl Dice {
    fn roll(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / u32::MAX as f32
    }
}

/// Sound that changes all the time like music and voices do: three voices with overtones that change their notes, over a little noise.
fn sound(seed: u32, seconds: f32) -> Vec<f32> {
    let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9) | 1);
    let mut samples = vec![0.; (seconds * RATE as f32) as usize];
    for _ in 0..3 {
        let mut place = 0;
        while place < samples.len() {
            let length = ((0.08 + 0.5 * dice.roll()) * RATE as f32) as usize;
            let (pitch, loudness) = (120. * 8f32.powf(dice.roll()), 0.25 * dice.roll().powi(2));
            for (n, sample) in samples[place..].iter_mut().take(length).enumerate() {
                let time = n as f32 / RATE as f32;
                let fading = (time * 100.).min(1.) * (1. - n as f32 / length as f32);
                let wave = (1..5).map(|tone| (TAU * pitch * tone as f32 * time).sin() / tone as f32).sum::<f32>();
                *sample += wave * loudness * fading;
            }
            place += length;
        }
    }
    samples.iter_mut().for_each(|sample| *sample += (dice.roll() - 0.5) * 0.01);
    samples
}

fn quiet(seconds: f32) -> Vec<f32> {
    vec![0.; (seconds * RATE as f32) as usize]
}

/// A temporary folder with the episodes of one test.
struct Season {
    folder: PathBuf,
    files: Vec<PathBuf>,
}

impl Season {
    fn new(test: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("karfunkel-intros-{}-{test}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        Self { folder, files: Vec::new() }
    }

    /// Adds an episode of 4 minutes, of which the first is searched.
    fn add(&mut self, name: &str, parts: &[&[f32]], encoding: &[&str]) {
        let raw = self.folder.join("sound.raw");
        let samples = parts.concat();
        let bytes: Vec<u8> = samples.iter().flat_map(|s| ((s * 20000.) as i16).to_le_bytes()).collect();
        fs::write(&raw, bytes).unwrap();
        let path = self.folder.join(name);
        let mut command = ffmpeg::command();
        command.args(["-v", "error", "-y", "-f", "s16le", "-ar", &RATE.to_string(), "-ac", "1", "-i"]).arg(&raw);
        command.args(["-af", "apad=whole_dur=240"]).args(encoding).arg(&path);
        assert!(ffmpeg::spawn(&mut command).unwrap().wait().unwrap().success(), "ffmpeg failed for {name}");
        self.files.push(path);
    }

    fn intro(&self, episode: usize) -> Option<Range<f64>> {
        intros::find(&self.files[episode], &self.folder.join("cache"), &AtomicBool::new(false)).unwrap()
    }

    #[track_caller]
    fn assert_intro(&self, episode: usize, expected: Range<f64>) {
        let found = self.intro(episode).unwrap_or_else(|| panic!("no intro in episode {episode}"));
        // It ends a second early on purpose.
        let expected = expected.start..expected.end - 1.;
        let near = |a: f64, b: f64| (a - b).abs() < 0.75;
        assert!(near(found.start, expected.start) && near(found.end, expected.end), "{found:?}, not {expected:?}");
    }
}

impl Drop for Season {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

const AAC: &[&str] = &["-c:a", "aac", "-b:a", "96k"];
const OPUS: &[&str] = &["-c:a", "libopus", "-b:a", "48k"];

#[test]
fn finds_an_intro_after_cold_opens_whatever_the_encoder_and_loudness() {
    let mut season = Season::new("cold-open");
    let intro = sound(1, 25.);
    let quieter: Vec<f32> = intro.iter().map(|sample| sample * 0.3).collect();
    season.add("Show S01E01.mka", &[&sound(2, 11.37), &intro, &sound(3, 25.)], AAC);
    season.add("Show S01E02.mka", &[&sound(4, 5.013), &quieter, &sound(5, 30.)], OPUS);
    season.add("Show S01E03.mka", &[&intro, &sound(6, 35.)], &["-c:a", "aac", "-b:a", "48k", "-ac", "2"]);
    season.assert_intro(0, 11.37..36.37);
    season.assert_intro(1, 5.01..30.01);
    season.assert_intro(2, 0.0..25.);
}

#[test]
fn finds_nothing_where_an_episode_has_no_intro() {
    let mut season = Season::new("without");
    let intro = sound(11, 20.);
    season.add("Show - 01.mka", &[&sound(12, 60.)], AAC);
    season.add("Show - 02.mka", &[&sound(13, 15.), &intro, &sound(14, 25.)], AAC);
    season.add("Show - 03.mka", &[&sound(15, 9.5), &intro, &sound(16, 30.)], AAC);
    season.add("Show - 04.mka", &[&sound(17, 14.2), &intro, &sound(18, 26.)], AAC);
    assert_eq!(season.intro(0), None);
    // The neighbour without one does not hide it.
    season.assert_intro(1, 15.0..35.);
}

#[test]
fn a_scene_that_only_one_neighbour_has_is_no_intro() {
    let mut season = Season::new("scene");
    let scene = sound(21, 20.);
    season.add("Show S01E01.mka", &[&sound(22, 10.), &scene, &sound(23, 30.)], AAC);
    season.add("Show S01E02.mka", &[&sound(24, 20.), &scene, &sound(25, 20.)], AAC);
    season.add("Show S01E03.mka", &[&sound(26, 60.)], AAC);
    assert_eq!(season.intro(0), None);
}

#[test]
fn a_logo_silence_and_steady_sound_are_no_intro() {
    let mut season = Season::new("logo");
    let logo = sound(31, 8.);
    let hum: Vec<f32> = (0..20 * RATE).map(|n| (TAU * 440. * n as f32 / RATE as f32).sin() * 0.2).collect();
    season.add("Show E1.mka", &[&logo, &quiet(20.), &sound(32, 5.), &hum, &sound(33, 10.)], AAC);
    season.add("Show E2.mka", &[&logo, &quiet(20.), &sound(34, 8.), &hum, &sound(35, 10.)], OPUS);
    assert_eq!(season.intro(0), None);
}

#[test]
fn the_same_episode_under_another_number_has_no_intro() {
    let mut season = Season::new("same");
    let episode = sound(41, 65.);
    season.add("Show E1.mka", &[&episode], AAC);
    season.add("Show E2.mka", &[&episode], OPUS);
    assert_eq!(season.intro(0), None);
}

#[test]
fn speech_over_the_same_music_is_no_intro() {
    let mut season = Season::new("speech");
    let music = sound(51, 25.);
    let mixed = |seed| -> Vec<f32> { music.iter().zip(sound(seed, 25.)).map(|(m, s)| m * 0.7 + s).collect() };
    season.add("Show E1.mka", &[&sound(52, 10.), &mixed(53), &sound(54, 25.)], AAC);
    season.add("Show E2.mka", &[&sound(55, 12.), &mixed(56), &sound(57, 23.)], AAC);
    assert_eq!(season.intro(0), None);
}

#[test]
fn parts_of_a_film_and_files_without_sound_are_left_alone() {
    let mut season = Season::new("film");
    let intro = sound(61, 20.);
    season.add("Film Part 1.mka", &[&intro, &sound(62, 40.)], AAC);
    season.add("Film Part 2.mka", &[&intro, &sound(63, 40.)], AAC);
    assert_eq!(season.intro(0), None);
    let (folder, cancelled) = (&season.folder, AtomicBool::new(false));
    let files = ["E1.txt", "E2.txt"].map(|name| folder.join(name));
    files.iter().for_each(|file| fs::write(file, "no sound").unwrap());
    assert!(intros::find(&files[0], &folder.join("cache"), &cancelled).is_err());
}

#[test]
fn only_fingerprints_of_everything_searched_are_kept() {
    let mut season = Season::new("cut");
    season.add("Show E1.mka", &[&sound(71, 60.)], AAC);
    season.add("Show E2.mka", &[&sound(72, 60.)], AAC);
    let bytes = fs::read(&season.files[1]).unwrap();
    fs::write(&season.files[1], &bytes[..bytes.len() / 10]).unwrap();
    assert_eq!(season.intro(0), None);
    assert_eq!(fs::read_dir(season.folder.join("cache")).unwrap().count(), 1);
}

#[test]
fn files_without_a_length_do_not_hold_up_the_search() {
    let mut season = Season::new("live");
    season.add("Show E1.webm", &[&sound(81, 20.)], &["-c:a", "libopus", "-live", "1"]);
    season.add("Show E2.webm", &[&sound(82, 20.)], OPUS);
    let (file, cache) = (season.files[0].clone(), season.folder.join("cache"));
    let (sender, ended) = std::sync::mpsc::channel();
    std::thread::spawn(move || sender.send(intros::find(&file, &cache, &AtomicBool::new(false)).is_err()));
    assert_eq!(ended.recv_timeout(std::time::Duration::from_secs(60)), Ok(true));
}
