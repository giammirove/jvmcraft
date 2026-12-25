//! java_props_md.c and System.c: the system properties that come from the operating system

use std::ffi::{c_char, c_int, CStr};

use color_eyre::eyre::Result;

use crate::runtime::jvm::{vm, vm_mut, JavaThread};
use crate::runtime::types::Slot;

// The tables of locale_str.h, for Linux.

type Names = [(&'static str, &'static str)];

/// Names of locales without a country, and other ones.
const LOCALE_ALIASES: &Names = &[
    ("ar", "ar_EG"), ("be", "be_BY"), ("bg", "bg_BG"), ("br", "br_FR"), ("ca", "ca_ES"), ("cs", "cs_CZ"), ("cz", "cs_CZ"), ("da", "da_DK"),
    ("de", "de_DE"), ("el", "el_GR"), ("en", "en_US"), ("eo", "eo"), ("es", "es_ES"), ("et", "et_EE"), ("eu", "eu_ES"), ("fi", "fi_FI"),
    ("fr", "fr_FR"), ("ga", "ga_IE"), ("gl", "gl_ES"), ("he", "iw_IL"), ("hr", "hr_HR"), ("hs", "en_US"), ("hu", "hu_HU"), ("id", "in_ID"),
    ("in", "in_ID"), ("is", "is_IS"), ("it", "it_IT"), ("iw", "iw_IL"), ("ja", "ja_JP"), ("kl", "kl_GL"), ("ko", "ko_KR"), ("lt", "lt_LT"),
    ("lv", "lv_LV"), ("mk", "mk_MK"), ("nl", "nl_NL"), ("no", "no_NO"), ("pl", "pl_PL"), ("pt", "pt_PT"), ("ro", "ro_RO"), ("ru", "ru_RU"),
    ("se", "se_NO"), ("sk", "sk_SK"), ("sl", "sl_SI"), ("sq", "sq_AL"), ("sr", "sr_CS"), ("su", "fi_FI"), ("sv", "sv_SE"), ("th", "th_TH"),
    ("tr", "tr_TR"), ("ua", "en_US"), ("uk", "uk_UA"), ("vi", "vi_VN"), ("wa", "wa_BE"), ("zh", "zh_CN"), ("bokmal", "nb_NO"), ("bokmål", "nb_NO"),
    ("catalan", "ca_ES"), ("croatian", "hr_HR"), ("czech", "cs_CZ"), ("danish", "da_DK"), ("dansk", "da_DK"), ("deutsch", "de_DE"),
    ("dutch", "nl_NL"), ("eesti", "et_EE"), ("estonian", "et_EE"), ("finnish", "fi_FI"), ("français", "fr_FR"), ("french", "fr_FR"),
    ("galego", "gl_ES"), ("galician", "gl_ES"), ("german", "de_DE"), ("greek", "el_GR"), ("hebrew", "iw_IL"), ("hrvatski", "hr_HR"),
    ("hungarian", "hu_HU"), ("icelandic", "is_IS"), ("italian", "it_IT"), ("japanese", "ja_JP"), ("korean", "ko_KR"), ("lithuanian", "lt_LT"),
    ("norwegian", "no_NO"), ("nynorsk", "nn_NO"), ("polish", "pl_PL"), ("portuguese", "pt_PT"), ("romanian", "ro_RO"), ("russian", "ru_RU"),
    ("slovak", "sk_SK"), ("slovene", "sl_SI"), ("slovenian", "sl_SI"), ("spanish", "es_ES"), ("swedish", "sv_SE"), ("thai", "th_TH"),
    ("turkish", "tr_TR"),
];
const LANGUAGE_NAMES: &Names = &[
    ("C", "en"), ("POSIX", "en"), ("cz", "cs"), ("he", "iw"), ("hs", "en"), ("id", "in"), ("sh", "sr"), ("su", "fi"), ("ua", "en"), ("catalan", "ca"),
    ("croatian", "hr"), ("czech", "cs"), ("danish", "da"), ("dansk", "da"), ("deutsch", "de"), ("dutch", "nl"), ("finnish", "fi"), ("français", "fr"),
    ("french", "fr"), ("german", "de"), ("greek", "el"), ("hebrew", "he"), ("hrvatski", "hr"), ("hungarian", "hu"), ("icelandic", "is"),
    ("italian", "it"), ("japanese", "ja"), ("norwegian", "no"), ("polish", "pl"), ("portuguese", "pt"), ("romanian", "ro"), ("russian", "ru"),
    ("slovak", "sk"), ("slovene", "sl"), ("slovenian", "sl"), ("spanish", "es"), ("swedish", "sv"), ("turkish", "tr"),
];
const SCRIPT_NAMES: &Names = &[
    ("cyrillic", "Cyrl"), ("devanagari", "Deva"), ("iqtelif", "Latn"), ("latin", "Latn"), ("Arab", "Arab"), ("Cyrl", "Cyrl"), ("Deva", "Deva"),
    ("Ethi", "Ethi"), ("Hans", "Hans"), ("Hant", "Hant"), ("Latn", "Latn"), ("Sund", "Sund"), ("Syrc", "Syrc"), ("Tfng", "Tfng"),
];
const COUNTRY_NAMES: &Names = &[
    ("RN", "US"), ("YU", "CS"),
];
const VARIANT_NAMES: &Names = &[
    ("nynorsk", "NY"),
];

/// mapLookup
fn look_up(names: &Names, name: &str) -> Option<&'static str> {
    names.iter().find(|(key, _)| *key == name).map(|(_, value)| *value)
}

/// What a category of the locale says. All but the language may be missing.
#[derive(Debug, PartialEq)]
struct Locale {
    language: String,
    script: Option<&'static str>,
    country: Option<String>,
    variant: Option<&'static str>,
    /// As in its name, which isn't reliable.
    encoding: String,
}

impl Locale {
    fn of(category: c_int) -> Locale {
        // SAFETY: only asks for the name, and this is before other threads could set it.
        let name = unsafe { libc::setlocale(category, std::ptr::null()) };
        // SAFETY: it is a string.
        let name = if name.is_null() { "C".into() } else { unsafe { CStr::from_ptr(name) }.to_string_lossy() };
        Self::parse(&name)
    }

    /// ParseLocale: `language_country.encoding@variant`
    fn parse(name: &str) -> Locale {
        let split = |name: &str| {
            let end = name.find('.').or_else(|| name.find('@')).unwrap_or(name.len());
            (name[..end].to_owned(), name[end..].to_owned())
        };
        let name = if matches!(name, "C" | "POSIX") { "en_US" } else { name };
        let (mut place, rest) = split(name);
        if let Some(full) = look_up(LOCALE_ALIASES, &place) { full.clone_into(&mut place); }
        let (language, country) = match place.split_once('_') {
            Some((language, country)) => (language, Some(country)),
            None => (place.as_str(), None),
        };
        let (encoding, variant) = match rest.split_once('@') {
            Some((encoding, variant)) => (encoding, Some(variant)),
            None => (rest.as_str(), None),
        };
        Locale {
            language: look_up(LANGUAGE_NAMES, language).unwrap_or(language).to_owned(),
            script: variant.and_then(|variant| look_up(SCRIPT_NAMES, variant)),
            country: country.map(|country| look_up(COUNTRY_NAMES, country).unwrap_or(country).to_owned()),
            variant: variant.and_then(|variant| look_up(VARIANT_NAMES, variant)),
            encoding: encoding.trim_start_matches('.').to_owned(),
        }
    }

    /// The encoding of its text.
    fn encoding(&self) -> String {
        if self.encoding == "ISO8859-15" { return self.encoding.clone(); }
        // SAFETY: a string, which stays until the locale changes.
        let name = unsafe { CStr::from_ptr(libc::nl_langinfo(libc::CODESET)) }.to_string_lossy();
        match &*name {
            "" => "ISO8859-1",
            "646" => "ISO646-US",
            // Without JIS0212, which that of Linux doesn't have.
            "EUC-JP" => "EUC-JP-LINUX",
            #[cfg(target_os = "macos")]
            "US-ASCII" if ["LANG", "LC_ALL", "LC_CTYPE"].iter().all(|name| std::env::var_os(name).is_none_or(|value| value.is_empty())) => "UTF-8",
            name => name,
        }.to_owned()
    }
}

/// user.name and user.home: of the user database, or else the environment.
fn user_name_and_home() -> (String, String) {
    // SAFETY: the VM starts with one thread, so nobody else calls getpwuid.
    let entry = unsafe { libc::getpwuid(libc::getuid()).as_ref() };
    // SAFETY: the entry has strings.
    let text = |s: *const c_char| unsafe { CStr::from_ptr(s) }.to_string_lossy().into_owned();
    let name = entry.map_or("?".to_owned(), |e| text(e.pw_name));
    let home = entry.map(|e| text(e.pw_dir)).filter(|home| home.len() > 1)
        .or_else(|| std::env::var("HOME").ok().filter(|home| !home.is_empty()));
    (name, home.unwrap_or("?".to_owned()))
}

/// os.name and os.version
fn system_name_and_version() -> (String, String) {
    // SAFETY: made of characters; uname fills the fields, with a zero behind each.
    let (name, version) = unsafe {
        let mut found: libc::utsname = std::mem::zeroed();
        libc::uname(&mut found);
        (CStr::from_ptr(found.sysname.as_ptr()).to_string_lossy().into_owned(), CStr::from_ptr(found.release.as_ptr()).to_string_lossy().into_owned())
    };
    // WebAssembly is none of the platforms that Java knows. The class library is that of Linux on x86-64,
    // and what is native here behaves like it.
    let name = if cfg!(target_family = "wasm") { "Linux".to_owned() } else if cfg!(target_os = "macos") { "Mac OS X".to_owned() } else { name };
    (name, version)
}

/// ARCHPROPNAME
const ARCHITECTURE: &str = if cfg!(any(target_arch = "x86_64", target_family = "wasm")) { "amd64" } else { std::env::consts::ARCH };

impl JavaThread {
    /// `SystemProps$Raw.platformProperties`: a String[], where the constants of that class say which is where.
    /// The others stay null.
    pub(crate) fn platform_properties(&mut self) -> Result<Slot> {
        // SAFETY: the VM starts with one thread.
        unsafe { libc::setlocale(libc::LC_ALL, c"".as_ptr()); }
        let (format, display) = (Locale::of(libc::LC_CTYPE), Locale::of(libc::LC_MESSAGES));
        let encoding = format.encoding();
        // SAFETY: isatty takes any number.
        let of_terminal = |fd| (unsafe { libc::isatty(fd) } == 1).then(|| encoding.clone());
        let (system, version) = system_name_and_version();
        let (user, home) = user_name_and_home();
        let Ok(directory) = std::env::current_dir() else {
            return Err(self.throw_exception_msg("java/lang/Error", "Properties init: Could not determine current working directory.").into());
        };
        let text = |value: &str| Some(value.to_owned());

        let properties = [
            ("_os_name_NDX", Some(system)),
            ("_os_version_NDX", Some(version)),
            ("_os_arch_NDX", text(ARCHITECTURE)),
            ("_file_separator_NDX", text("/")),
            ("_path_separator_NDX", text(":")),
            ("_line_separator_NDX", text("\n")),
            ("_sun_jnu_encoding_NDX", if cfg!(target_os = "macos") { text("UTF-8") } else { text(&encoding) }),
            ("_stdin_encoding_NDX", of_terminal(libc::STDIN_FILENO)),
            ("_stdout_encoding_NDX", of_terminal(libc::STDOUT_FILENO)),
            ("_stderr_encoding_NDX", of_terminal(libc::STDERR_FILENO)),
            ("_native_encoding_NDX", Some(encoding)),
            ("_sun_io_unicode_encoding_NDX", text("UnicodeLittle")),
            ("_sun_cpu_endian_NDX", text("little")),
            ("_sun_arch_data_model_NDX", text("64")),
            ("_java_io_tmpdir_NDX", text("/tmp")),
            ("_user_name_NDX", Some(user)),
            ("_user_home_NDX", Some(home)),
            ("_user_dir_NDX", Some(directory.to_string_lossy().into_owned())),
            ("_format_language_NDX", Some(format.language)),
            ("_format_script_NDX", format.script.and_then(text)),
            ("_format_country_NDX", format.country),
            ("_format_variant_NDX", format.variant.and_then(text)),
            ("_display_language_NDX", Some(display.language)),
            ("_display_script_NDX", display.script.and_then(text)),
            ("_display_country_NDX", display.country),
            ("_display_variant_NDX", display.variant.and_then(text)),
        ];

        const RAW: &str = "jdk/internal/util/SystemProps$Raw";
        // The numbers differ between releases of the class library.
        let len = vm!(self, class_loader).get_static_field(RAW, "FIXED_LENGTH")?.as_int() as usize;
        let mut values = vec![Slot::NULL; len];
        for (constant, value) in properties {
            let Some(value) = value else { continue };
            let index = vm!(self, class_loader).get_static_field(RAW, constant)?.as_int() as usize;
            values[index] = Slot::obj_ref(vm!(self, heap).alloc_string(vm_mut!(self, class_loader), &value)?);
        }
        Ok(Slot::obj_ref(vm!(self, heap).alloc_array("java/lang/String", values, len)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_locales() {
        let parts = |name| {
            let l = Locale::parse(name);
            (l.language, l.script, l.country, l.variant, l.encoding)
        };
        let country = |name: &str| Some(name.to_owned());
        assert_eq!(parts("C"), ("en".into(), None, country("US"), None, "".into()));
        assert_eq!(parts("C.UTF-8"), ("en".into(), None, None, None, "UTF-8".into()));
        assert_eq!(parts("de_AT.UTF-8"), ("de".into(), None, country("AT"), None, "UTF-8".into()));
        assert_eq!(parts("he"), ("iw".into(), None, country("IL"), None, "".into()));
        assert_eq!(parts("sr_YU.UTF-8@latin"), ("sr".into(), Some("Latn"), country("CS"), None, "UTF-8".into()));
        assert_eq!(parts("no_NO@nynorsk"), ("no".into(), None, country("NO"), Some("NY"), "".into()));
    }
}
