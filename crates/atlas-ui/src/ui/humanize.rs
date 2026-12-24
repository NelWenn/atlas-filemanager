//! Sizes, dates, counts and names, the way the language of the interface writes them.

use atlas_core::fs::mounts::{list_drives, DriveInfo};
use chrono::{DateTime, Datelike, Local, TimeDelta, Timelike, Utc};
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::SystemTime;

/// What people call a volume: "Macintosh HD", and by its letter too on Windows: "Data (D:)".
pub(crate) fn drive_name(drive: &DriveInfo) -> String {
    if !cfg!(windows) {
        return drive.label.clone();
    }
    let root = drive.mount_point.to_string_lossy();
    // A volume nobody named is labelled with its root.
    let label = if drive.label == root {
        rust_i18n::t!("cleanup_local_volume").into_owned()
    } else {
        drive.label.clone()
    };
    format!("{label} ({})", root.trim_end_matches('\\'))
}

/// The name of a folder. The root of a volume goes by the volume's.
pub(crate) fn folder_name(path: &Path) -> String {
    volume_name(path)
        .or_else(|| atlas_model::file_entry::place_name(path))
        .unwrap_or_else(|| atlas_core::util::display::display_name(path))
}

/// Folders such as "Downloads" have a name in every language, whatever the disk says.
/// To be told again whenever the language changes.
pub(crate) fn name_places() {
    // ponytail: asked once, so one moved while the app runs goes by its real name until then.
    static PLACES: OnceLock<Vec<(&str, PathBuf)>> = OnceLock::new();
    let places = PLACES.get_or_init(usual_places).iter();
    atlas_model::file_entry::name_places(
        places.map(|(name, path)| (path.clone(), rust_i18n::t!(*name).into_owned())),
    );
}

fn usual_places() -> Vec<(&'static str, PathBuf)> {
    let mut places = vec![
        ("sidebar_desktop", dirs::desktop_dir()),
        ("sidebar_documents", dirs::document_dir()),
        ("sidebar_downloads", dirs::download_dir()),
        ("sidebar_pictures", dirs::picture_dir()),
        ("sidebar_music", dirs::audio_dir()),
        ("sidebar_videos", dirs::video_dir()),
    ];
    // Explorer translates these too, even the ones left behind by a folder moved elsewhere.
    if cfg!(windows) {
        let home = dirs::home_dir();
        let users = home.as_deref().and_then(Path::parent);
        let inside = |name, folder| (name, home.as_ref().map(|home| home.join(folder)));
        let program_files = |name, variable| (name, std::env::var_os(variable).map(PathBuf::from));
        places.extend([
            inside("sidebar_desktop", "Desktop"),
            inside("sidebar_documents", "Documents"),
            inside("sidebar_downloads", "Downloads"),
            inside("sidebar_pictures", "Pictures"),
            inside("sidebar_music", "Music"),
            inside("sidebar_videos", "Videos"),
            inside("place_favorites", "Favorites"),
            inside("place_links", "Links"),
            inside("place_saved_games", "Saved Games"),
            inside("place_searches", "Searches"),
            (
                "place_users",
                users
                    .filter(|path| path.ends_with("Users"))
                    .map(PathBuf::from),
            ),
            program_files("place_programs", "ProgramFiles"),
            program_files("place_programs_x86", "ProgramFiles(x86)"),
        ]);
    }
    let known = places.into_iter();
    known
        .filter_map(|(name, path)| Some((name, path?)))
        .collect()
}

/// `None` for anything but the root of a known volume.
pub(crate) fn volume_name(path: &Path) -> Option<String> {
    let drives = path.parent().is_none().then(list_drives)?;
    let drive = drives.iter().find(|drive| drive.mount_point == path)?;
    Some(drive_name(drive))
}

fn language(locale: &str) -> &str {
    locale.split(['-', '_']).next().unwrap_or(locale)
}

/// 1,234.5 rather than 1.234,5 or 1 234,5.
fn has_decimal_point(locale: &str) -> bool {
    matches!(language(locale), "en" | "ja" | "ko" | "zh") || matches!(locale, "es-MX" | "es-419")
}

/// `1,2 Mo` in French, `1.2 MB` in English. Precision grows with the unit.
pub(crate) fn format_size(bytes: u64) -> String {
    size_in(&rust_i18n::locale(), bytes)
}

fn size_in(locale: &str, bytes: u64) -> String {
    let lang = language(locale);
    let units = match lang {
        "fr" => ["o", "Ko", "Mo", "Go", "To"],
        "ru" | "uk" => ["Б", "КБ", "МБ", "ГБ", "ТБ"],
        _ => ["B", "KB", "MB", "GB", "TB"],
    };
    let (mut value, mut unit) = (bytes as f64, 0);
    // What would round up to 1024 already reads better in the next unit.
    while value >= 1023.5 && unit + 1 < units.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit < 2 {
        let whole = grouped_in(locale, value.round() as u64);
        return format!("{whole} {}", units[unit]);
    }
    let digits = if unit == 2 { 1 } else { 2 };
    let text = format!("{value:.digits$}");
    let text = if has_decimal_point(locale) {
        text
    } else {
        text.replace('.', ",")
    };
    format!("{text} {}", units[unit])
}

/// What the system says went wrong, without the error number nobody needs.
pub(crate) fn reason(error: &str) -> Cow<'_, str> {
    if error.contains("vault_access_denied") {
        return rust_i18n::t!("vault_access_denied");
    }
    let system = error.split(" (os error ").next();
    system.unwrap_or_default().into()
}

/// "4 012" in French, "4,012" in English.
pub(crate) fn grouped(number: u64) -> String {
    grouped_in(&rust_i18n::locale(), number)
}

fn grouped_in(locale: &str, number: u64) -> String {
    let apart = match language(locale) {
        _ if has_decimal_point(locale) => ',',
        "de" | "es" | "it" | "nl" | "pt" | "tr" | "vi" => '.',
        _ => '\u{a0}',
    };
    let digits = number.to_string();
    let mut text = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            text.push(apart);
        }
        text.push(digit);
    }
    text
}

/// "1 élément", "17 éléments".
pub(crate) fn count_items(items: usize) -> String {
    // French and Portuguese count nothing in the singular.
    let zero_is_one = matches!(language(&rust_i18n::locale()), "fr" | "pt");
    if items == 1 || (items == 0 && zero_is_one) {
        rust_i18n::t!("root_status_item", items = items).into_owned()
    } else {
        rust_i18n::t!("root_status_items", items = grouped(items as u64)).into_owned()
    }
}

/// "1 sélectionné", "3 sélectionnés".
pub(crate) fn count_selected(selected: usize) -> String {
    if selected == 1 {
        rust_i18n::t!("root_status_selected_one").into_owned()
    } else {
        rust_i18n::t!("root_status_selected", sel = grouped(selected as u64)).into_owned()
    }
}

/// Dates already written, valid for one minute in one language.
#[derive(Default)]
struct Dates {
    minute: i64,
    locale: String,
    written: HashMap<SystemTime, (String, String)>,
}

/// "Aujourd'hui à 14:03", "Hier à 09:12", then the date itself.
///
/// Rows ask again on every frame, and reading the rules of a time zone is slow on
/// Windows: what was written is kept until the clock moves on.
pub(crate) fn format_date(time: SystemTime) -> String {
    written(time).0
}

/// For a narrow column: the time of a file of today, the day of any other.
pub(crate) fn format_date_short(time: SystemTime) -> String {
    written(time).1
}

/// About as wide as a date gets, to know whether a column has room for them.
pub(crate) fn longest_date() -> String {
    // The evening of 28 September 2000.
    format_date(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(970_174_680))
}

fn written(time: SystemTime) -> (String, String) {
    thread_local!(static DATES: RefCell<Dates> = RefCell::default());
    let locale = rust_i18n::locale();
    let minute = Utc::now().timestamp() / 60;
    DATES.with_borrow_mut(|dates| {
        if dates.minute != minute || dates.locale != *locale || dates.written.len() > 4096 {
            *dates = Dates {
                minute,
                locale: locale.to_string(),
                written: HashMap::new(),
            };
        }
        dates
            .written
            .entry(time)
            .or_insert_with(|| date_in(&locale, time.into(), Local::now()))
            .clone()
    })
}

/// The date in full, and in short.
fn date_in(locale: &str, at: DateTime<Local>, now: DateTime<Local>) -> (String, String) {
    let lang = language(locale);
    let american = lang == "en";
    let time = if american {
        let (afternoon, hour) = at.hour12();
        let half = if afternoon { "PM" } else { "AM" };
        format!("{hour}:{:02} {half}", at.minute())
    } else {
        format!("{:02}:{:02}", at.hour(), at.minute())
    };
    // Between a day and its time.
    let joint = match lang {
        "fr" => " à ",
        "en" => " at ",
        "de" => " um ",
        "es" | "it" | "pl" | "ru" | "uk" => ", ",
        _ => " ",
    };
    let is_today = at.date_naive() == now.date_naive();
    let day = if is_today {
        today(lang).0.to_string()
    } else if at.date_naive() == (now - TimeDelta::days(1)).date_naive() {
        today(lang).1.to_string()
    } else {
        let (day, year) = (at.day(), at.year());
        let month = months(lang)
            .split(' ')
            .nth(at.month0() as usize)
            .unwrap_or_default();
        match lang {
            "en" => format!("{month} {day}, {year}"),
            "de" => format!("{day}. {month} {year}"),
            "pt" => format!("{day} de {month} de {year}"),
            "ru" => format!("{day} {month} {year} г."),
            "uk" => format!("{day} {month} {year} р."),
            "vi" => format!("{day} thg {}, {year}", at.month()),
            "ja" | "zh" => format!("{year}年{}月{day}日", at.month()),
            "ko" => format!("{year}년 {}월 {day}일", at.month()),
            _ => format!("{day} {month} {year}"),
        }
    };
    let full = format!("{day}{joint}{time}");
    (full, if is_today { time } else { day })
}

fn today(lang: &str) -> (&'static str, &'static str) {
    match lang {
        "fr" => ("Aujourd’hui", "Hier"),
        "de" => ("Heute", "Gestern"),
        "es" => ("Hoy", "Ayer"),
        "it" => ("Oggi", "Ieri"),
        "nl" => ("Vandaag", "Gisteren"),
        "pl" => ("Dzisiaj", "Wczoraj"),
        "pt" => ("Hoje", "Ontem"),
        "ru" => ("Сегодня", "Вчера"),
        "uk" => ("Сьогодні", "Учора"),
        "sv" => ("Idag", "Igår"),
        "tr" => ("Bugün", "Dün"),
        "vi" => ("Hôm nay", "Hôm qua"),
        "ja" => ("今日", "昨日"),
        "ko" => ("오늘", "어제"),
        "zh" => ("今天", "昨天"),
        _ => ("Today", "Yesterday"),
    }
}

/// Short month names; languages that write months as numbers have none.
fn months(lang: &str) -> &'static str {
    match lang {
        "fr" => "janv. févr. mars avr. mai juin juil. août sept. oct. nov. déc.",
        "de" => "Jan. Feb. März Apr. Mai Juni Juli Aug. Sept. Okt. Nov. Dez.",
        "es" => "ene feb mar abr may jun jul ago sept oct nov dic",
        "it" => "gen feb mar apr mag giu lug ago set ott nov dic",
        "nl" => "jan feb mrt apr mei jun jul aug sep okt nov dec",
        "pl" => "sty lut mar kwi maj cze lip sie wrz paź lis gru",
        "pt" => "jan. fev. mar. abr. mai. jun. jul. ago. set. out. nov. dez.",
        "ru" => "янв. февр. мар. апр. мая июн. июл. авг. сент. окт. нояб. дек.",
        "uk" => "січ. лют. бер. квіт. трав. черв. лип. серп. вер. жовт. лист. груд.",
        "sv" => "jan. feb. mars apr. maj juni juli aug. sep. okt. nov. dec.",
        "tr" => "Oca Şub Mar Nis May Haz Tem Ağu Eyl Eki Kas Ara",
        _ => "Jan Feb Mar Apr May Jun Jul Aug Sep Oct Nov Dec",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn sizes_read_like_the_language_of_the_interface() {
        assert_eq!(size_in("fr", 234), "234 o");
        assert_eq!(size_in("fr", 1_000), "1\u{a0}000 o");
        assert_eq!(size_in("fr", 48_230), "47 Ko");
        assert_eq!(size_in("fr", 2_202_010), "2,1 Mo");
        assert_eq!(size_in("en-US", 2_202_010), "2.1 MB");
        assert_eq!(size_in("de", 5_368_709_120), "5,00 GB");
        // Never "1024 KB".
        assert_eq!(size_in("en", 1_048_575), "1.0 MB");
        assert_eq!(size_in("es-MX", 2_202_010), "2.1 MB");
    }

    #[test]
    fn thousands_are_parted_like_the_language_does() {
        assert_eq!(grouped_in("fr", 7), "7");
        assert_eq!(grouped_in("fr", 48_213), "48\u{a0}213");
        assert_eq!(grouped_in("en-US", 1_288_490_188), "1,288,490,188");
        assert_eq!(grouped_in("pt-BR", 100_000), "100.000");
    }

    #[test]
    fn recent_dates_are_named_and_older_ones_spelled_out() {
        let at = |d, h, m| Local.with_ymd_and_hms(2026, 12, d, h, m, 0).unwrap();
        let now = at(22, 15, 0);
        for (lang, at, full, short) in [
            ("fr", at(22, 2, 28), "Aujourd’hui à 02:28", "02:28"),
            ("fr", at(21, 23, 5), "Hier à 23:05", "Hier"),
            ("fr", at(3, 9, 7), "3 déc. 2026 à 09:07", "3 déc. 2026"),
            ("en", at(3, 0, 7), "Dec 3, 2026 at 12:07 AM", "Dec 3, 2026"),
            ("ja", at(3, 9, 7), "2026年12月3日 09:07", "2026年12月3日"),
        ] {
            assert_eq!(date_in(lang, at, now), (full.into(), short.into()));
        }
        for lang in "fr de es it nl pl pt ru uk sv tr en".split(' ') {
            assert_eq!(months(lang).split(' ').count(), 12, "{lang}");
        }
    }
}
