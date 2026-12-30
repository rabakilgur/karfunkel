//! What the core and mpv say when something fails, and its German. Unlike the other texts, these arrive ready made, with their values in them.

/// From `crates/core`. The first that fits counts, so those with more words of their own come first. Each `{}` may hold another message.
#[rustfmt::skip]
pub const CORE: &[(&str, &str)] = &[
    ("Without video and audio there is nothing left to convert.", "Ohne Video und Audio bleibt nichts zum Konvertieren übrig."),
    ("With these choices nothing of the input is left to convert.", "Mit dieser Auswahl bleibt von der Datei nichts zum Konvertieren übrig."),
    ("{} cannot hold the {} {} as it is. Choose a codec instead of Copy.", "{} kann {}-{} nicht unverändert enthalten. Statt „Kopieren“ einen Codec wählen."),
    ("{} cannot hold {} video.", "{} kann kein {}-Video enthalten."),
    ("{} cannot hold {} audio.", "{} kann kein {}-Audio enthalten."),
    ("video", "Video"),
    ("audio", "Audio"),
    ("The output would overwrite the input. Choose another name.", "Die neue Datei würde das Original überschreiben. Bitte einen anderen Namen wählen."),
    ("Could not write {}: {}.", "{} lässt sich nicht speichern: {}."),
    ("Could not write {}: {}", "{} lässt sich nicht speichern: {}"),
    ("a file with that name exists already", "Es gibt schon eine Datei mit diesem Namen"),
    ("you are not allowed to write to that folder", "In diesem Ordner dürfen Sie nichts speichern"),
    ("the folder does not exist", "Der Ordner ist nicht vorhanden"),
    ("there is not enough space on the drive", "Auf dem Laufwerk ist nicht genug Platz"),
    ("Windows does not allow that name", "Windows lässt diesen Namen nicht zu"),
    ("There is not enough space on the drive.", "Auf dem Laufwerk ist nicht genug Platz."),
    ("Access to the input or the output was denied.", "Der Zugriff auf eine der beiden Dateien wurde verweigert."),
    ("Could not read the input: {}", "Die Datei lässt sich nicht lesen: {}"),
    ("Could not start ffmpeg: {}", "ffmpeg konnte nicht starten: {}"),
    ("Lost ffmpeg: {}", "Die Verbindung zu ffmpeg ist abgebrochen: {}"),
    ("ffmpeg stopped without saying why.", "ffmpeg wurde ohne Angabe von Gründen beendet."),
    ("Port {} is in use by another program or reserved by Windows", "Port {} wird von einem anderen Programm benutzt oder ist von Windows reserviert"),
    ("Cannot listen on port {}: {}", "Port {} lässt sich nicht öffnen: {}"),
    ("Cannot create a directory for temporary files: {}", "Es lässt sich kein Ordner für temporäre Dateien erstellen: {}"),
    ("could not load {}: LoadLibraryExW failed: {}", "{} lässt sich nicht laden: {}"),
    ("could not load {}: {}", "{} lässt sich nicht laden: {}"),
    ("mpv could not be created", "Es ist nicht genug Arbeitsspeicher frei"),
];

/// From mpv, ffmpeg and RIFE, as far as people are likely to meet them.
#[rustfmt::skip]
pub const LIBRARIES: &[(&str, &str)] = &[
    ("loading failed", "Laden fehlgeschlagen"),
    ("unrecognized file format", "unbekanntes Dateiformat"),
    ("Failed to recognize file format.", "Unbekanntes Dateiformat."),
    ("no audio or video data played", "keine Audio- oder Videodaten gefunden"),
    ("audio output initialization failed", "Tonausgabe fehlgeschlagen"),
    ("video output initialization failed", "Bildausgabe fehlgeschlagen"),
    ("Failed to open {}.", "{} lässt sich nicht öffnen."),
    ("HTTP error {}", "HTTP-Fehler {}"),
    ("Could not connect to server", "Der Server ist nicht erreichbar"),
    ("Could not resolve hostname", "Der Server wurde nicht gefunden. Besteht eine Verbindung zum Internet?"),
    ("Timeout was reached", "Der Server antwortet nicht"),
    ("Server returned nothing (no headers, no data)", "Der Server hat nichts gesendet"),
    ("SSL peer certificate or SSH remote key was not OK", "Das Zertifikat des Servers ist ungültig"),
    ("No such file or directory", "Datei oder Ordner nicht vorhanden"),
    ("Permission denied", "Zugriff verweigert"),
    ("Invalid data found when processing input", "Die Datei ist beschädigt oder hat ein unbekanntes Format"),
    ("no GPU here runs the engine", "Keine Grafikkarte in diesem Computer ist dafür geeignet"),
    ("there is no Vulkan on this computer: install the driver of the graphics card", "Vulkan fehlt auf diesem Computer. Bitte den Treiber der Grafikkarte installieren"),
    ("Vulkan does not start: its driver is missing or damaged", "Vulkan startet nicht, da der Treiber der Grafikkarte fehlt oder beschädigt ist"),
    // What it was doing comes first.
    ("{}: out of graphics memory", "Der Speicher der Grafikkarte ist voll ({})"),
    ("{}: out of memory", "Der Arbeitsspeicher ist voll ({})"),
    ("{}: the driver has stopped", "Der Treiber der Grafikkarte ist abgestürzt ({})"),
];
