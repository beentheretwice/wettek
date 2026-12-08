//! UI string table. Closed key set + exhaustive match per language: adding a
//! language without translating every key is a compile error. Language is
//! auto-detected from the OS UI language and overridable in the menu
//! (persisted in settings as "auto" | "en" | "fr").

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    En,
    Fr,
}

pub fn resolve(setting: &str) -> Lang {
    match setting {
        "en" => Lang::En,
        "fr" => Lang::Fr,
        _ => detect(),
    }
}

#[cfg(windows)]
pub fn detect() -> Lang {
    use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;
    const LANG_FRENCH: u16 = 0x0C;
    let langid = unsafe { GetUserDefaultUILanguage() };
    if langid & 0x3FF == LANG_FRENCH { Lang::Fr } else { Lang::En }
}

#[cfg(not(windows))]
pub fn detect() -> Lang {
    Lang::En
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum T {
    StartRecording,
    Stop,
    Pause,
    Resume,
    PausedChip,
    FinalizingFiles,
    LookingForDevices,
    Microphone,
    SystemAudio,
    DefaultSuffix,
    SearchHint,
    ChipTranscribed,
    ChipSummarized,
    ChipImported,
    Clear,
    InTranscripts,
    Indexing,
    PreviousRecordings,
    ListTagline,
    NoRecordingsYet,
    NoMatch,
    ClearSearchFilters,
    View,
    Incomplete,
    Transcribe,
    Importing,
    MenuImportVibe,
    MenuRefreshDevices,
    MenuOpenFolder,
    MenuSettings,
    MenuLanguage,
    LangAuto,
    MenuHover,
    InstallEntry,
    UninstallEntry,
    Back,
    Summarize,
    ReSummarize,
    OpenFolderLower,
    CopyTranscript,
    Copied,
    FindHint,
    Prev,
    Next,
    NoTranscriptYet,
    NoMatches,
    CopyLine,
    CopyWithTimeSpeaker,
    CopySummary,
    CopyFolderPath,
    OpenFolder,
    Tasks,
    Queued,
    Working,
    Starting,
    Cancel,
    SettingsTitle,
    SummariesHeader,
    BaseUrl,
    Model,
    ApiKey,
    MaxChars,
    Save,
    InstalledOk,
    UninstalledOk,
    InstallEnvMissing,
    InstallFailed,
    SummarizeFailed,
    VibeImportFailed,
    VibeImportResult,
    SettingsSaved,
    SettingsSaveFailed,
    SpaceKey,
    SettingsAutoSummarize,
    VocabLabel,
    SummaryExtraLabel,
    TranscribeFailed,
    JobPause,
    JobPaused,
    JobResume,
    Transcribing,
    SystemDefault,
}

pub fn tr(lang: Lang, key: T) -> &'static str {
    use Lang::*;
    use T::*;
    match (lang, key) {
        (En, StartRecording) => "Start recording",
        (Fr, StartRecording) => "Démarrer l'enregistrement",
        (En, Stop) => "Stop",
        (Fr, Stop) => "Arrêter",
        (En, Pause) => "Pause",
        (Fr, Pause) => "Pause",
        (En, Resume) => "Resume",
        (Fr, Resume) => "Reprendre",
        (En, PausedChip) => "PAUSED",
        (Fr, PausedChip) => "PAUSE",
        (En, FinalizingFiles) => "Finalizing files…",
        (Fr, FinalizingFiles) => "Finalisation des fichiers…",
        (En, LookingForDevices) => "looking for audio devices…",
        (Fr, LookingForDevices) => "recherche des périphériques audio…",
        (En, Microphone) => "Microphone",
        (Fr, Microphone) => "Microphone",
        (En, SystemAudio) => "System audio",
        (Fr, SystemAudio) => "Audio système",
        (En, DefaultSuffix) => "(default)",
        (Fr, DefaultSuffix) => "(par défaut)",
        (En, SearchHint) => "search titles or \"term + term\" (Ctrl+F)",
        (Fr, SearchHint) => "rechercher titres ou « terme + terme » (Ctrl+F)",
        (En, ChipTranscribed) => "transcribed",
        (Fr, ChipTranscribed) => "transcrits",
        (En, ChipSummarized) => "summarized",
        (Fr, ChipSummarized) => "résumés",
        (En, ChipImported) => "imported",
        (Fr, ChipImported) => "importés",
        (En, Clear) => "clear",
        (Fr, Clear) => "effacer",
        (En, InTranscripts) => "in transcripts:",
        (Fr, InTranscripts) => "dans les transcriptions :",
        (En, Indexing) => "indexing…",
        (Fr, Indexing) => "indexation…",
        (En, PreviousRecordings) => "Previous recordings",
        (Fr, PreviousRecordings) => "Enregistrements précédents",
        (En, ListTagline) => "48 kHz mono Opus · transcription-ready",
        (Fr, ListTagline) => "Opus mono 48 kHz · prêt à transcrire",
        (En, NoRecordingsYet) => "No recordings yet",
        (Fr, NoRecordingsYet) => "Aucun enregistrement",
        (En, NoMatch) => "No recordings match",
        (Fr, NoMatch) => "Aucun enregistrement ne correspond",
        (En, ClearSearchFilters) => "clear search and filters",
        (Fr, ClearSearchFilters) => "effacer recherche et filtres",
        (En, View) => "view",
        (Fr, View) => "voir",
        (En, Incomplete) => "incomplete",
        (Fr, Incomplete) => "incomplet",
        (En, Transcribe) => "transcribe",
        (Fr, Transcribe) => "transcrire",
        (En, Importing) => "importing…",
        (Fr, Importing) => "importation…",
        (En, MenuImportVibe) => "Import from Vibe",
        (Fr, MenuImportVibe) => "Importer depuis Vibe",
        (En, MenuRefreshDevices) => "Refresh devices",
        (Fr, MenuRefreshDevices) => "Actualiser les périphériques",
        (En, MenuOpenFolder) => "Open recordings folder",
        (Fr, MenuOpenFolder) => "Ouvrir le dossier des enregistrements",
        (En, MenuSettings) => "Settings…",
        (Fr, MenuSettings) => "Paramètres…",
        (En, MenuLanguage) => "Language",
        (Fr, MenuLanguage) => "Langue",
        (En, LangAuto) => "Auto (system)",
        (Fr, LangAuto) => "Auto (système)",
        (En, MenuHover) => "Import · Refresh · Folder · Settings · Language · Install",
        (Fr, MenuHover) => "Importer · Actualiser · Dossier · Paramètres · Langue · Installer",
        (En, InstallEntry) => "Install to Start Menu",
        (Fr, InstallEntry) => "Installer dans le menu Démarrer",
        (En, UninstallEntry) => "Uninstall wettek",
        (Fr, UninstallEntry) => "Désinstaller wettek",
        (En, Back) => "< Recordings",
        (Fr, Back) => "< Enregistrements",
        (En, Summarize) => "summarize",
        (Fr, Summarize) => "résumer",
        (En, ReSummarize) => "re-summarize",
        (Fr, ReSummarize) => "re-résumer",
        (En, OpenFolderLower) => "open folder",
        (Fr, OpenFolderLower) => "ouvrir le dossier",
        (En, CopyTranscript) => "copy transcript",
        (Fr, CopyTranscript) => "copier la transcription",
        (En, Copied) => "copied",
        (Fr, Copied) => "copié",
        (En, FindHint) => "find in transcript",
        (Fr, FindHint) => "chercher dans la transcription",
        (En, Prev) => "prev",
        (Fr, Prev) => "préc.",
        (En, Next) => "next",
        (Fr, Next) => "suiv.",
        (En, NoTranscriptYet) => "no transcript yet — use `transcribe` from the list",
        (Fr, NoTranscriptYet) => "pas encore de transcription — utilisez « transcrire » dans la liste",
        (En, NoMatches) => "no matches",
        (Fr, NoMatches) => "aucun résultat",
        (En, CopyLine) => "Copy line",
        (Fr, CopyLine) => "Copier la ligne",
        (En, CopyWithTimeSpeaker) => "Copy with time and speaker",
        (Fr, CopyWithTimeSpeaker) => "Copier avec heure et locuteur",
        (En, CopySummary) => "Copy summary",
        (Fr, CopySummary) => "Copier le résumé",
        (En, CopyFolderPath) => "Copy folder path",
        (Fr, CopyFolderPath) => "Copier le chemin du dossier",
        (En, OpenFolder) => "Open folder",
        (Fr, OpenFolder) => "Ouvrir le dossier",
        (En, Tasks) => "Tasks",
        (Fr, Tasks) => "Tâches",
        (En, Queued) => "queued",
        (Fr, Queued) => "en file",
        (En, Working) => "working…",
        (Fr, Working) => "en cours…",
        (En, Starting) => "starting…",
        (Fr, Starting) => "démarrage…",
        (En, Cancel) => "cancel",
        (Fr, Cancel) => "annuler",
        (En, SettingsTitle) => "Settings",
        (Fr, SettingsTitle) => "Paramètres",
        (En, SummariesHeader) => "Summaries (OpenAI-compatible LLM)",
        (Fr, SummariesHeader) => "Résumés (LLM compatible OpenAI)",
        (En, BaseUrl) => "Base URL",
        (Fr, BaseUrl) => "URL de base",
        (En, Model) => "Model",
        (Fr, Model) => "Modèle",
        (En, ApiKey) => "API key (empty = pi auth or KIMI/OPENAI env)",
        (Fr, ApiKey) => "Clé API (vide = auth pi ou env KIMI/OPENAI)",
        (En, MaxChars) => "Max transcript chars",
        (Fr, MaxChars) => "Caractères max de transcription",
        (En, Save) => "Save",
        (Fr, Save) => "Enregistrer",
        (En, InstalledOk) => "installed — wettek is in the Start Menu",
        (Fr, InstalledOk) => "installé — wettek est dans le menu Démarrer",
        (En, UninstalledOk) => "uninstalled — Start Menu shortcut and program files removed",
        (Fr, UninstalledOk) => "désinstallé — raccourci et fichiers supprimés",
        (En, InstallEnvMissing) => "install: LOCALAPPDATA/APPDATA not set",
        (Fr, InstallEnvMissing) => "installation : LOCALAPPDATA/APPDATA introuvable",
        (En, InstallFailed) => "install failed",
        (Fr, InstallFailed) => "échec de l'installation",
        (En, SummarizeFailed) => "summarize failed",
        (Fr, SummarizeFailed) => "échec du résumé",
        (En, VibeImportFailed) => "vibe import failed",
        (Fr, VibeImportFailed) => "échec de l'import vibe",
        (En, VibeImportResult) => "vibe import: {a} imported, {b} already there",
        (Fr, VibeImportResult) => "import vibe : {a} importés, {b} déjà présents",
        (En, SettingsSaved) => "settings saved",
        (Fr, SettingsSaved) => "paramètres enregistrés",
        (En, SettingsSaveFailed) => "settings save failed",
        (Fr, SettingsSaveFailed) => "échec de l'enregistrement des paramètres",
        (En, SpaceKey) => "Space",
        (Fr, SpaceKey) => "Espace",
        (En, SettingsAutoSummarize) => "Automatic notes: transcribe + summarize new recordings",
        (Fr, SettingsAutoSummarize) => "Notes automatiques : transcrire et résumer les nouveaux enregistrements",
        (En, VocabLabel) => "Transcription vocabulary (one group per line; empty = vocab.txt)",
        (Fr, VocabLabel) => "Vocabulaire de transcription (un groupe par ligne ; vide = vocab.txt)",
        (En, SummaryExtraLabel) => "Extra summary instructions (global)",
        (Fr, SummaryExtraLabel) => "Instructions de résumé supplémentaires (global)",
        (En, TranscribeFailed) => "transcription failed",
        (Fr, TranscribeFailed) => "échec de la transcription",
        (En, JobPause) => "pause",
        (Fr, JobPause) => "pause",
        (En, JobPaused) => "paused",
        (Fr, JobPaused) => "en pause",
        (En, JobResume) => "resume",
        (Fr, JobResume) => "reprendre",
        (En, Transcribing) => "transcribing…",
        (Fr, Transcribing) => "transcription…",
        (En, SystemDefault) => "system default",
        (Fr, SystemDefault) => "périphérique par défaut",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_setting() {
        assert_eq!(resolve("en"), Lang::En);
        assert_eq!(resolve("fr"), Lang::Fr);
    }

    #[test]
    fn key_strings_differ() {
        assert_ne!(tr(Lang::En, T::StartRecording), tr(Lang::Fr, T::StartRecording));
        assert_eq!(tr(Lang::Fr, T::StartRecording), "Démarrer l'enregistrement");
        assert_eq!(tr(Lang::En, T::View), "view");
        assert_eq!(tr(Lang::Fr, T::View), "voir");
    }

    #[test]
    fn brand_and_tech_stay_stable() {
        assert_eq!(tr(Lang::Fr, T::Microphone), "Microphone");
        assert_eq!(tr(Lang::Fr, T::Pause), "Pause");
    }
}
