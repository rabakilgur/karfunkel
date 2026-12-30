//! Subtitles from speech with the real program and its network, which is too large to download for every run. To run it: put the network where the app has it and add `-- --ignored`.

use std::{
    fs,
    os::windows::io::AsRawHandle,
    path::{Path, PathBuf},
    process::{self, Command},
    sync::mpsc,
    thread,
    time::Duration,
};

use karfunkel_core::speech::{self, Job, Progress, Request};
use windows::Win32::{Foundation::HANDLE, Storage::FileSystem::LockFile};

/// Sentences for Windows to say, each with the pause behind it in seconds.
const SENTENCES: [(&str, u32); 4] = [
    ("The train to Hamburg leaves in ten minutes.", 12),
    ("My brother is already waiting for us.", 25),
    ("Look, the river is frozen.", 3),
    ("When I was a child, we used to go skating on it every winter.", 2),
];

/// Writes them to a file, without a sound.
fn say(file: &Path) {
    let parts: String = SENTENCES
        .iter()
        .map(|(text, pause)| format!("$b.AppendText('{text}'); $b.AppendBreak([TimeSpan]::FromSeconds({pause}));"))
        .collect();
    let script = format!(
        "Add-Type -A System.Speech; $b = New-Object System.Speech.Synthesis.PromptBuilder([Globalization.CultureInfo]'en-US'); {parts} \
         $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; $s.SetOutputToWaveFile('{}'); $s.Speak($b); $s.Dispose()",
        file.display()
    );
    assert!(Command::new("powershell").args(["-NoProfile", "-Command", &script]).status().unwrap().success());
}

/// The times in seconds and the text of every subtitle.
fn read(file: &Path) -> Vec<(f64, f64, String)> {
    let time = |text: &str| {
        text.replace(',', ".").split(':').fold(0., |time, part| time * 60. + part.trim().parse::<f64>().unwrap())
    };
    let content = fs::read_to_string(file).unwrap();
    let cues = content.split("\n\n").filter(|cue| !cue.trim().is_empty());
    cues.map(|cue| {
        let mut lines = cue.lines().skip(1);
        let (start, end) = lines.next().unwrap().split_once(" --> ").unwrap();
        (time(start), time(end), lines.collect::<Vec<_>>().join(" "))
    })
    .collect()
}

/// Runs a job to its end. The player jumps to `jump` while the first step is being computed.
fn all_steps(request: &Request, position: f64, jump: Option<f64>) -> Vec<Progress> {
    let (sender, progress) = mpsc::channel();
    let job = Job::start(request.clone(), position, move |step| drop(sender.send(step))).unwrap();
    if let Some(jump) = jump {
        thread::sleep(Duration::from_millis(200));
        job.follow(jump);
    }
    std::iter::from_fn(|| progress.recv_timeout(Duration::from_secs(120)).ok()).collect()
}

#[test]
#[ignore = "needs the network of 265 MB"]
fn speech_becomes_subtitles_from_the_middle_on() {
    assert!(speech::has_model() && speech::supported());
    let folder = std::env::temp_dir().join(format!("karfunkel speech ü {}", process::id()));
    fs::create_dir_all(&folder).unwrap();
    let video: PathBuf = folder.join(format!("Größe {}.wav", process::id()));
    say(&video);
    let duration = (fs::metadata(&video).unwrap().len() - 44) as f64 / 44_100.;
    let request =
        Request { video: video.clone(), sound: video.clone(), stream: 0, duration, language: None, translate: false };
    assert_eq!(speech::kept(&video), []);

    // A drive that fails in the middle. What was understood before stays.
    let broken = fs::File::open(&video).unwrap();
    let half = u32::try_from(fs::metadata(&video).unwrap().len() / 2).unwrap();
    // SAFETY: the handle is open.
    unsafe { LockFile(HANDLE(broken.as_raw_handle()), half, 0, 100_000, 0) }.unwrap();
    let steps = all_steps(&request, 0., None);
    assert!(matches!(steps.last(), Some(Progress::Failed(_))), "{steps:?}");
    drop(broken);
    let first = speech::kept(&video).pop().expect("the first sentence");
    fs::remove_file(first.file.with_extension("json")).unwrap();

    // The player jumps back while the end is being done.
    let steps = all_steps(&request, 30., Some(0.));
    let Some(Progress::Done(Some(subtitles))) = steps.last() else { panic!("{steps:?}") };
    assert_eq!(subtitles.language, "en");
    let Some(Progress::Text(_, done)) = steps.iter().find(|step| matches!(step, Progress::Text(..))) else {
        panic!("{steps:?}")
    };
    assert!(done.len() == 1 && done[0].0 == 30., "the player's place comes first: {steps:?}");

    let cues = read(&subtitles.file);
    let text = cues.iter().map(|cue| &*cue.2).collect::<Vec<_>>().join(" ").to_lowercase();
    for word in ["hamburg", "brother", "river", "skating"] {
        assert_eq!(text.matches(word).count(), 1, "{text}");
    }
    assert!(cues.windows(2).all(|pair| pair[0].1 <= pair[1].0 + 0.001 && pair[0].0 < pair[1].0), "{cues:?}");
    // Nothing is shown in the long pauses.
    let gaps: Vec<_> = cues.windows(2).map(|pair| pair[1].0 - pair[0].1).collect();
    assert!(gaps.iter().any(|gap| *gap > 10.) && gaps.iter().any(|gap| *gap > 22.), "{cues:?}");

    // The next time there is nothing left to do.
    assert_eq!(speech::kept(&video), std::slice::from_ref(subtitles));
    assert_eq!(all_steps(&request, 0., None), [Progress::Done(Some(subtitles.clone()))]);
    for file in [subtitles.file.clone(), subtitles.file.with_extension("json")] {
        fs::remove_file(file).unwrap();
    }
    fs::remove_dir_all(&folder).unwrap();
}
