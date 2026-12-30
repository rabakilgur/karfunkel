//! Subtitles from speech with the real program and its network, which is too large to download for every run. To run it: put the network where the app has it and add `-- --ignored`.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{self, Command},
    sync::mpsc,
    time::Duration,
};

use karfunkel_core::speech::{self, Job, Progress, Request};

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

#[test]
#[ignore = "needs the network of 265 MB"]
fn speech_becomes_subtitles_from_the_middle_on() {
    assert!(speech::has_model() && speech::supported());
    let folder = std::env::temp_dir().join(format!("karfunkel speech ü {}", process::id()));
    fs::create_dir_all(&folder).unwrap();
    let video: PathBuf = folder.join("Größe.wav");
    say(&video);
    let duration = (fs::metadata(&video).unwrap().len() - 44) as f64 / 44_100.;
    let request =
        Request { video: video.clone(), sound: video.clone(), stream: 0, duration, language: None, translate: false };
    assert_eq!(speech::kept(&video), []);

    let (sender, progress) = mpsc::channel();
    let job = Job::start(request.clone(), 30., move |step| drop(sender.send(step))).unwrap();
    let mut steps = Vec::new();
    while let Ok(step) = progress.recv_timeout(Duration::from_secs(120)) {
        steps.push(step);
    }
    drop(job);
    let Some(Progress::Done(Some(subtitles))) = steps.last() else { panic!("{steps:?}") };
    assert_eq!(subtitles.language, "en");
    let Some(Progress::Text(_, done)) = steps.iter().find(|step| matches!(step, Progress::Text(..))) else {
        panic!("{steps:?}")
    };
    assert!(done.len() == 1 && done[0].0 == 30., "the player's place comes first: {steps:?}");

    let cues = read(&subtitles.file);
    let text = cues.iter().map(|cue| &*cue.2).collect::<Vec<_>>().join(" ").to_lowercase();
    for word in ["hamburg", "brother", "river", "skating"] {
        assert!(text.contains(word), "{text}");
    }
    assert!(cues.windows(2).all(|pair| pair[0].1 <= pair[1].0 + 0.001 && pair[0].0 < pair[1].0), "{cues:?}");
    // Nothing is shown in the long pauses.
    let gaps: Vec<_> = cues.windows(2).map(|pair| pair[1].0 - pair[0].1).collect();
    assert!(gaps.iter().any(|gap| *gap > 10.) && gaps.iter().any(|gap| *gap > 22.), "{cues:?}");

    // The next time there is nothing left to do.
    assert_eq!(speech::kept(&video), std::slice::from_ref(subtitles));
    let (sender, progress) = mpsc::channel();
    let _job = Job::start(request, 0., move |step| drop(sender.send(step))).unwrap();
    assert_eq!(progress.recv_timeout(Duration::from_secs(2)).unwrap(), Progress::Done(Some(subtitles.clone())));
    fs::remove_dir_all(&folder).unwrap();
}
