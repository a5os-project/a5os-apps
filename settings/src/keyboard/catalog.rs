//! Readable names and search for keyboard layouts and input methods. Files
//! are read and parsed on workers. The interface only waits for the result.
use super::sources::{Source, ibus, xkb};
use gtk::{gio, glib};
use roxmltree::{Document, Node, ParsingOptions};
use std::{
    collections::{HashMap, HashSet},
    ffi::OsStr,
    fs,
    path::PathBuf,
    time::Duration,
};

const RULES: &str = "/usr/share/X11/xkb/rules";
const COMPONENTS: &str = "/usr/share/ibus/component";

/// Input methods in Debian that many people look for by language. Each is
/// offered with instructions as long as none of its engines is installed.
const PACKAGES: &[(&str, &[&str], &str, &str, &str)] = &[
    (
        "ibus-libpinyin",
        &["libpinyin"],
        "zh_CN",
        "Intelligent Pinyin",
        "mandarin simplified 拼音 中文",
    ),
    (
        "ibus-chewing",
        &["chewing"],
        "zh_TW",
        "Chewing",
        "mandarin traditional zhuyin bopomofo taiwan 注音 中文",
    ),
    (
        "ibus-cangjie",
        &["cangjie", "quick"],
        "zh_HK",
        "Cangjie",
        "cantonese traditional quick hong kong 倉頡 中文",
    ),
    (
        "ibus-rime",
        &["rime"],
        "zh",
        "Rime",
        "mandarin cantonese pinyin 中文",
    ),
    (
        "ibus-table-wubi",
        &["table:wubi-jidian86", "table:wubi-haifeng86"],
        "zh_CN",
        "Wubi",
        "mandarin simplified 五笔 中文",
    ),
    (
        "ibus-mozc",
        &["mozc-jp", "mozc-on"],
        "ja",
        "Mozc",
        "kana kanji romaji hiragana 日本語",
    ),
    ("ibus-hangul", &["hangul"], "ko", "Hangul", "한국어 한글"),
    (
        "ibus-unikey",
        &["Unikey"],
        "vi",
        "Unikey",
        "telex vni tiếng việt",
    ),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Layout,
    Method,
    /// Not installed. Holds the Debian package that supplies it.
    Missing(&'static str),
}

/// Preference between equally good matches.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Tier {
    /// A language's own input method, as ranked by its authors.
    Method,
    Missing,
    Layout,
    Variant,
    /// Generic engines, of which one package can add hundreds.
    OtherMethod,
    Rare,
}

pub struct Entry {
    pub source: Source,
    pub name: String,
    pub detail: String,
    pub kind: Kind,
    pub suggested: bool,
    tier: Tier,
    /// Folded words, each after a space, so " de" finds a word that starts so.
    title: String,
    terms: String,
}

impl Entry {
    pub fn installed(&self) -> bool {
        !matches!(self.kind, Kind::Missing(_))
    }

    /// How well all words match. Lower is better.
    fn rank(&self, id: &str, words: &[String]) -> Option<u8> {
        if self.source.1.eq_ignore_ascii_case(id) {
            return Some(0);
        }
        let all = |test: &dyn Fn(&String) -> bool| words.iter().all(test);
        if words.is_empty() {
            None
        } else if self.title.starts_with(&words.concat()) {
            Some(1)
        } else if self.tier == Tier::Layout && all(&|word| self.terms.contains(word)) {
            // Germany means German before it means Romanian (Germany).
            Some(2)
        } else if all(&|word| self.title.contains(word)) {
            Some(3)
        } else if all(&|word| self.title.contains(word) || self.terms.contains(word)) {
            Some(4)
        } else {
            all(&|word| self.title.contains(&word[1..]) || self.terms.contains(&word[1..]))
                .then_some(5)
        }
    }
}

/// Compare without accents, case or punctuation.
fn fold(text: &str) -> String {
    let plain = glib::normalize(text, glib::NormalizeMode::All);
    let mut folded = String::new();
    for word in plain
        .to_lowercase()
        .replace(|c| ('\u{300}'..='\u{36f}').contains(&c), "")
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
    {
        folded.push(' ');
        folded.push_str(word);
    }
    folded
}

/// The same name in the account's language, for search only.
fn translated(domain: &str, name: &str) -> String {
    if name.is_empty() {
        return String::new();
    }
    glib::dgettext(Some(domain), name).into()
}

/// English language and country names from iso-codes, by their codes.
#[derive(Default)]
struct Names {
    languages: HashMap<String, String>,
    countries: HashMap<String, String>,
}

impl Names {
    fn parse(languages: &str, countries: &str) -> Self {
        let rows = |text: &str, key: &str| match serde_json::from_str(text) {
            Ok(serde_json::Value::Object(mut data)) => match data.remove(key) {
                Some(serde_json::Value::Array(rows)) => rows,
                _ => Vec::new(),
            },
            _ => Vec::new(),
        };
        let mut names = Self::default();
        for row in rows(languages, "639-3") {
            if let Some(name) = row["name"].as_str() {
                for code in ["alpha_2", "alpha_3"] {
                    if let Some(code) = row[code].as_str() {
                        names.languages.insert(code.into(), name.into());
                    }
                }
            }
        }
        for row in rows(countries, "3166-1") {
            if let (Some(code), Some(name)) = (
                row["alpha_2"].as_str(),
                row["common_name"].as_str().or(row["name"].as_str()),
            ) {
                names.countries.insert(code.into(), name.into());
            }
        }
        names
    }

    fn language(&self, code: &str) -> &str {
        let code = code.split('_').next().unwrap_or_default();
        self.languages.get(code).map_or("", |name| name)
    }

    fn country(&self, code: &str) -> &str {
        self.countries.get(code).map_or("", |name| name)
    }

    fn terms(&self, languages: &[&str], countries: &[&str]) -> String {
        let mut terms = String::new();
        for code in languages {
            let name = self.language(code);
            for text in [name, &translated("iso_639-3", name)] {
                terms.push_str(&fold(text));
            }
        }
        for code in countries {
            let name = self.country(code);
            for text in [name, &translated("iso_3166-1", name)] {
                terms.push_str(&fold(text));
            }
            terms.push_str(match *code {
                "GB" => " uk britain england",
                "US" => " usa america",
                _ => "",
            });
        }
        terms
    }
}

/// The language and country of this account, such as `da` and `DK`.
struct Locale {
    language: String,
    country: String,
}

impl Locale {
    fn current() -> Self {
        // Settings such as da_DK.UTF-8 come first, followed by less exact forms.
        Self::parse(glib::language_names().first().map_or("", |name| name))
    }

    fn parse(name: &str) -> Self {
        let name = name.split(['.', '@']).next().unwrap_or_default();
        let (language, country) = name.split_once('_').unwrap_or((name, ""));
        Self {
            language: language.into(),
            country: country.into(),
        }
    }

    fn speaks(&self, names: &Names, code: &str) -> bool {
        let own = names.language(&self.language);
        !own.is_empty() && own == names.language(code)
    }
}

fn child<'a>(node: Node<'a, 'a>, name: &str) -> Option<Node<'a, 'a>> {
    node.children().find(|child| child.has_tag_name(name))
}

fn text<'a>(node: Node<'a, 'a>, name: &str) -> &'a str {
    child(node, name)
        .and_then(|child| child.text())
        .unwrap_or_default()
        .trim()
}

fn codes<'a>(item: Node<'a, 'a>, list: &str) -> Vec<&'a str> {
    child(item, list)
        .into_iter()
        .flat_map(|list| list.children())
        .filter_map(|code| code.text().filter(|_| code.is_element()))
        .map(str::trim)
        .collect()
}

fn document(xml: &str) -> Option<Document<'_>> {
    // The rules name an external DTD. It is never fetched.
    let options = ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    Document::parse_with_options(xml, options).ok()
}

/// Layouts and variants from one XKB rules file.
fn layouts(xml: &str, rare: bool, names: &Names, locale: &Locale) -> Vec<Entry> {
    let Some(document) = document(xml) else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    for layout in document
        .descendants()
        .filter(|node| node.has_tag_name("layout"))
    {
        let Some(item) = child(layout, "configItem") else {
            continue;
        };
        let base = text(item, "name");
        let own = (codes(item, "languageList"), codes(item, "countryList"));
        let variants = child(layout, "variantList");
        let variants = variants
            .iter()
            .flat_map(|list| list.children())
            .filter_map(|variant| child(variant, "configItem"));
        for (item, variant) in std::iter::once((item, false)).chain(variants.map(|v| (v, true))) {
            let (id, name) = (text(item, "name"), text(item, "description"));
            // "custom" is a placeholder without keys until someone writes it.
            if id.is_empty() || name.is_empty() || base == "custom" {
                continue;
            }
            // A variant lists only languages and countries that differ.
            let languages = match codes(item, "languageList") {
                list if list.is_empty() => own.0.clone(),
                list => list,
            };
            let countries = match codes(item, "countryList") {
                list if list.is_empty() => own.1.clone(),
                list => list,
            };
            let source = if variant {
                xkb(&format!("{base}+{id}"))
            } else {
                xkb(id)
            };
            entries.push(Entry {
                name: name.into(),
                detail: match countries[..] {
                    [country] if !variant => names.country(country).into(),
                    _ => String::new(),
                },
                kind: Kind::Layout,
                suggested: !variant
                    && !rare
                    && countries.contains(&locale.country.as_str())
                    && languages.iter().any(|code| locale.speaks(names, code)),
                tier: match (rare, variant) {
                    (true, _) => Tier::Rare,
                    (false, true) => Tier::Variant,
                    (false, false) => Tier::Layout,
                },
                title: fold(name),
                terms: fold(&source.1)
                    + &fold(&translated("xkeyboard-config", name))
                    + &names.terms(&languages, &countries),
                source,
            });
        }
    }
    entries
}

fn method(
    id: &str,
    language: &str,
    name: &str,
    kind: Kind,
    tier: Tier,
    names: &Names,
    locale: &Locale,
) -> Entry {
    let country = language.split_once('_').map_or("", |(_, country)| country);
    // Shell uses the same form in the top bar and in its switcher.
    let title = match names.language(language) {
        "" => format!("Other ({name})"),
        language => format!("{language} ({name})"),
    };
    Entry {
        source: ibus(id),
        detail: match kind {
            Kind::Missing(_) => "Input method, not installed".into(),
            _ => "Input method".into(),
        },
        kind,
        suggested: matches!(tier, Tier::Method | Tier::Missing)
            && locale.speaks(names, language)
            && (country.is_empty() || locale.country.is_empty() || country == locale.country),
        tier,
        title: fold(&title),
        terms: fold(id) + " input method ime" + &names.terms(&[language], &[country]),
        name: title,
    }
}

/// Engines from a component file or from the list a package prints, and the
/// command for that list if the file names one.
fn engines(xml: &str, names: &Names, locale: &Locale) -> (Vec<Entry>, Option<String>) {
    let Some(document) = document(xml) else {
        return Default::default();
    };
    let root = document.root_element();
    let Some(list) = (if root.has_tag_name("engines") {
        Some(root)
    } else {
        child(root, "engines")
    }) else {
        return Default::default();
    };
    let entries = list
        .children()
        .filter(|node| node.has_tag_name("engine"))
        .filter_map(|engine| {
            let (id, name) = (text(engine, "name"), text(engine, "longname"));
            // IBus repeats every XKB layout as an engine of its own.
            if id.is_empty() || id.starts_with("xkb:") {
                return None;
            }
            let tier = match text(engine, "rank").parse::<i32>() {
                Ok(50..) => Tier::Method,
                _ => Tier::OtherMethod,
            };
            let mut entry = method(
                id,
                text(engine, "language"),
                if name.is_empty() { id } else { name },
                Kind::Method,
                tier,
                names,
                locale,
            );
            let domain = [text(engine, "textdomain"), text(root, "textdomain")]
                .into_iter()
                .find(|domain| !domain.is_empty());
            if let Some(domain) = domain {
                entry.terms.push_str(&fold(&translated(domain, name)));
            }
            Some(entry)
        })
        .collect();
    (entries, list.attribute("exec").map(str::to_owned))
}

/// Ask an installed input method for its engines, exactly as IBus does.
async fn ask(command: String) -> Option<String> {
    let args = glib::shell_parse_argv(command).ok()?;
    let args: Vec<&OsStr> = args.iter().map(AsRef::as_ref).collect();
    let flags = gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE;
    let child = gio::Subprocess::newv(&args, flags).ok()?;
    let output =
        glib::future_with_timeout(Duration::from_secs(5), child.communicate_utf8_future(None))
            .await;
    match output {
        Ok(Ok((text, _))) if child.is_successful() => text.map(Into::into),
        _ => {
            child.force_exit();
            None
        }
    }
}

fn component_files() -> Vec<PathBuf> {
    let folders = std::env::var_os("IBUS_COMPONENT_PATH").unwrap_or(COMPONENTS.into());
    let mut files: Vec<_> = std::env::split_paths(&folders)
        .filter_map(|folder| fs::read_dir(folder).ok())
        .flatten()
        .filter_map(|file| Some(file.ok()?.path()))
        .filter(|path| path.extension().is_some_and(|kind| kind == "xml"))
        .collect();
    files.sort();
    files
}

#[derive(Default)]
pub struct Catalog {
    entries: Vec<Entry>,
    index: HashMap<Source, usize>,
}

impl Catalog {
    pub async fn load() -> Self {
        let first = gio::spawn_blocking(|| {
            let read = |path: PathBuf| fs::read_to_string(path).unwrap_or_default();
            let iso = |name: &str| read(format!("/usr/share/iso-codes/json/{name}.json").into());
            let names = Names::parse(&iso("iso_639-3"), &iso("iso_3166-1"));
            let locale = Locale::current();
            let mut entries = Vec::new();
            // Personal and administrator rules come first, as in Shell.
            let rules = [
                (glib::user_config_dir().join("xkb/rules"), false),
                ("/etc/xkb/rules".into(), false),
                (RULES.into(), false),
                (RULES.into(), true),
            ];
            for (folder, rare) in rules {
                let file = if rare {
                    "evdev.extras.xml"
                } else {
                    "evdev.xml"
                };
                entries.extend(layouts(&read(folder.join(file)), rare, &names, &locale));
            }
            let mut commands = Vec::new();
            for file in component_files() {
                let (engines, command) = engines(&read(file), &names, &locale);
                entries.extend(engines);
                commands.extend(command);
            }
            (names, locale, entries, commands)
        })
        .await;
        let Ok((names, locale, mut entries, commands)) = first else {
            return Self::default();
        };
        // Start all of them before waiting for the first.
        let lists: Vec<_> = commands
            .into_iter()
            .map(|command| glib::spawn_future_local(ask(command)))
            .collect();
        let mut generated = Vec::new();
        for list in lists {
            generated.extend(list.await.ok().flatten());
        }
        gio::spawn_blocking(move || {
            for xml in generated {
                entries.extend(engines(&xml, &names, &locale).0);
            }
            Self::new(entries, &names, &locale)
        })
        .await
        .unwrap_or_default()
    }

    fn new(mut entries: Vec<Entry>, names: &Names, locale: &Locale) -> Self {
        let installed: HashSet<_> = entries.iter().map(|entry| entry.source.clone()).collect();
        for (package, ids, language, name, terms) in PACKAGES {
            if ids.iter().any(|id| installed.contains(&ibus(id))) {
                continue;
            }
            let kind = Kind::Missing(package);
            let mut entry = method(ids[0], language, name, kind, Tier::Missing, names, locale);
            entry.terms.push_str(&fold(terms));
            entries.push(entry);
        }
        // The first definition of an ID wins. Sorting keeps their order.
        let mut seen = HashSet::new();
        entries.retain(|entry| seen.insert(entry.source.clone()));
        entries.sort_by(|a, b| a.title.cmp(&b.title));
        let index = entries.iter().enumerate();
        Self {
            index: index.map(|(i, entry)| (entry.source.clone(), i)).collect(),
            entries,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn entry(&self, index: usize) -> &Entry {
        &self.entries[index]
    }

    pub fn get(&self, source: &Source) -> Option<&Entry> {
        self.index.get(source).map(|index| &self.entries[*index])
    }

    pub fn works(&self, source: &Source) -> bool {
        self.get(source).is_some_and(Entry::installed)
    }

    /// The readable name, or the ID of a source this system does not know.
    pub fn name<'a>(&'a self, source: &'a Source) -> &'a str {
        self.get(source).map_or(&source.1, |entry| &entry.name)
    }

    /// Everything if the query is empty, otherwise the best matches first.
    pub fn search(&self, query: &str) -> Vec<usize> {
        let id = query.trim();
        let mut hits: Vec<usize> = (0..self.entries.len()).collect();
        if id.is_empty() {
            hits.sort_by_key(|index| !self.entries[*index].suggested);
            return hits;
        }
        let folded = fold(id);
        let words: Vec<_> = folded.split_whitespace().map(|w| format!(" {w}")).collect();
        let mut hits: Vec<_> = hits
            .into_iter()
            .filter_map(|index| {
                let entry = &self.entries[index];
                Some(((entry.rank(id, &words)?, entry.tier), index))
            })
            .collect();
        hits.sort_by_key(|(rank, _)| *rank);
        hits.into_iter().map(|(_, index)| index).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const XKB: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE xkbConfigRegistry SYSTEM "xkb.dtd">
<xkbConfigRegistry version="1.1">
  <modelList><model><configItem><name>pc105</name></configItem></model></modelList>
  <layoutList>
    <layout>
      <configItem><name>us</name><description>English (US)</description>
        <countryList><iso3166Id>US</iso3166Id></countryList>
        <languageList><iso639Id>eng</iso639Id></languageList></configItem>
      <variantList>
        <variant><configItem><name>chr</name><description>Cherokee</description>
          <languageList><iso639Id>chr</iso639Id></languageList></configItem></variant>
        <variant><configItem><name>intl</name>
          <description>English (US, intl., with dead keys)</description></configItem></variant>
      </variantList>
    </layout>
    <layout>
      <configItem>
        <!-- Keyboard indicator for German layouts -->
        <name>de</name><shortDescription>de</shortDescription><description>German</description>
        <countryList><iso3166Id>DE</iso3166Id></countryList>
        <languageList><iso639Id>deu</iso639Id></languageList></configItem>
      <variantList>
        <variant><configItem><name>nodeadkeys</name>
          <description>German (no dead keys)</description></configItem></variant>
        <variant><configItem><name>ro</name><description>Romanian (Germany)</description>
          <languageList><iso639Id>ron</iso639Id></languageList></configItem></variant>
      </variantList>
    </layout>
    <layout>
      <configItem><name>dk</name><description>Danish</description>
        <countryList><iso3166Id>DK</iso3166Id></countryList>
        <languageList><iso639Id>dan</iso639Id></languageList></configItem>
    </layout>
    <layout>
      <configItem><name>fr</name><description>French</description>
        <languageList><iso639Id>fra</iso639Id></languageList></configItem>
      <variantList><variant><configItem><name>bepo</name>
        <description>French (BÉPO)</description></configItem></variant></variantList>
    </layout>
    <layout>
      <configItem><name>cn</name><description>Chinese</description>
        <countryList><iso3166Id>CN</iso3166Id></countryList>
        <languageList><iso639Id>zho</iso639Id></languageList></configItem>
      <variantList><variant><configItem><name>altgr-pinyin</name>
        <description>Chinese (Hanyu Pinyin Letters, with AltGr dead keys)</description>
      </configItem></variant></variantList>
    </layout>
    <layout><configItem><name>custom</name>
      <description>A user-defined custom Layout</description></configItem></layout>
    <layout><configItem><name>broken</name></configItem></layout>
  </layoutList>
  <optionList><group><configItem><name>grp</name></configItem></group></optionList>
</xkbConfigRegistry>"#;

    const PINYIN: &str = r#"<engines><engine><name>libpinyin</name>
        <language>zh_CN</language><longname>Intelligent Pinyin</longname><rank>99</rank>
        </engine></engines>"#;

    fn names() -> Names {
        Names::parse(
            r#"{"639-3": [
                {"alpha_3": "eng", "alpha_2": "en", "name": "English"},
                {"alpha_3": "deu", "alpha_2": "de", "name": "German"},
                {"alpha_3": "dan", "alpha_2": "da", "name": "Danish"},
                {"alpha_3": "fra", "alpha_2": "fr", "name": "French"},
                {"alpha_3": "chr", "name": "Cherokee"},
                {"alpha_3": "zho", "alpha_2": "zh", "name": "Chinese"},
                {"alpha_3": "hin", "alpha_2": "hi", "name": "Hindi"},
                {"alpha_3": "kor", "alpha_2": "ko", "name": "Korean"}]}"#,
            r#"{"3166-1": [
                {"alpha_2": "US", "name": "United States"},
                {"alpha_2": "DE", "name": "Germany"},
                {"alpha_2": "DK", "name": "Denmark"},
                {"alpha_2": "CN", "name": "China"},
                {"alpha_2": "TW", "name": "Taiwan, Province of China", "common_name": "Taiwan"}]}"#,
        )
    }

    fn catalog(locale: &str, lists: &[&str]) -> Catalog {
        let (names, locale) = (names(), Locale::parse(locale));
        let mut entries = layouts(XKB, false, &names, &locale);
        for xml in lists {
            entries.extend(engines(xml, &names, &locale).0);
        }
        Catalog::new(entries, &names, &locale)
    }

    fn first(catalog: &Catalog, query: &str) -> Source {
        let hit = *catalog.search(query).first().expect(query);
        catalog.entry(hit).source.clone()
    }

    #[test]
    fn layouts_and_variants_have_readable_names() {
        let catalog = catalog("", &[]);
        let german = catalog.get(&xkb("de")).unwrap();
        assert_eq!((&*german.name, &*german.detail), ("German", "Germany"));
        let variant = catalog.get(&xkb("de+nodeadkeys")).unwrap();
        assert_eq!(variant.name, "German (no dead keys)");
        assert_eq!(variant.detail, "");
        for unknown in [xkb("custom"), xkb("broken"), xkb("nodeadkeys"), ibus("de")] {
            assert!(catalog.get(&unknown).is_none());
        }
        let unknown = xkb("nosuch+thing");
        assert_eq!(catalog.name(&unknown), "nosuch+thing");
        assert!(!catalog.works(&unknown) && catalog.works(&xkb("us+intl")));
    }

    #[test]
    fn search_covers_language_country_name_and_code() {
        let catalog = catalog("", &[]);
        for (query, id) in [
            ("german", "de"),
            ("GERMANY", "de"),
            ("romanian germany", "de+ro"),
            ("de", "de"),
            ("de+nodeadkeys", "de+nodeadkeys"),
            ("nodeadkeys", "de+nodeadkeys"),
            ("german no dead", "de+nodeadkeys"),
            ("dead keys german", "de+nodeadkeys"),
            ("denmark", "dk"),
            ("usa", "us"),
            ("united states", "us"),
            ("cherokee", "us+chr"),
            ("bepo", "fr+bepo"),
            ("BÉPO", "fr+bepo"),
            // The middle of a word is the last resort.
            ("anish", "dk"),
        ] {
            assert_eq!(first(&catalog, query), xkb(id), "{query}");
        }
        for query in ["klingon", "german denmark", "+", "?!"] {
            assert!(catalog.search(query).is_empty(), "{query}");
        }
        // A variant for another language does not belong to its parent's.
        let english = catalog.search("english");
        assert!(english.iter().all(|i| catalog.entry(*i).name != "Cherokee"));
    }

    #[test]
    fn an_empty_search_lists_everything_with_suggestions_first() {
        for (locale, expected) in [
            ("da_DK.UTF-8", vec!["Danish"]),
            ("de_DE", vec!["German"]),
            // Neither the language nor the country is enough for a layout.
            ("de_DK", vec![]),
            ("C", vec![]),
            (
                "zh_CN.UTF-8",
                vec![
                    "Chinese",
                    "Chinese (Intelligent Pinyin)",
                    "Chinese (Rime)",
                    "Chinese (Wubi)",
                ],
            ),
        ] {
            let catalog = catalog(locale, &[]);
            let all = catalog.search(" ");
            assert_eq!(all.len(), catalog.entries.len());
            let suggested: Vec<_> = all
                .iter()
                .map(|i| catalog.entry(*i))
                .take_while(|entry| entry.suggested)
                .map(|entry| &*entry.name)
                .collect();
            assert_eq!(suggested, expected, "{locale}");
        }
    }

    #[test]
    fn missing_input_methods_name_their_package_until_installed() {
        let without = catalog("", &[]);
        let source = first(&without, "pinyin");
        assert_eq!(source, ibus("libpinyin"));
        let entry = without.get(&source).unwrap();
        assert_eq!(entry.kind, Kind::Missing("ibus-libpinyin"));
        assert_eq!(entry.name, "Chinese (Intelligent Pinyin)");
        assert!(!without.works(&source));
        assert_eq!(first(&without, "拼音"), source);
        assert_eq!(first(&without, "taiwan"), ibus("chewing"));

        let with = catalog("", &[PINYIN]);
        assert_eq!(first(&with, "pinyin"), source);
        assert!(with.works(&source));
        assert_eq!(with.get(&source).unwrap().name, entry.name);
        // Any engine of a package counts, not only the first.
        let list =
            r#"<engines><engine><name>mozc-on</name><language>ja</language></engine></engines>"#;
        let mozc = catalog("", &[list]);
        assert!(mozc.works(&ibus("mozc-on")) && mozc.get(&ibus("mozc-jp")).is_none());
    }

    #[test]
    fn component_files_list_engines_or_name_a_command() {
        let (names, locale) = (names(), Locale::parse(""));
        let read = |xml| engines(xml, &names, &locale);
        let (list, command) = read(
            r#"<component><name>org.freedesktop.IBus.Hangul</name><engines>
                <engine><name>hangul</name><language>ko</language>
                  <longname>Hangul</longname><rank>99</rank></engine>
                <engine><name>xkb:kr::kor</name><longname>Korean</longname></engine>
                <engine><longname>Nameless</longname></engine>
                <engine><name>odd</name><language>zz</language></engine>
            </engines></component>"#,
        );
        let found: Vec<_> = list.iter().map(|e| (&*e.source.1, &*e.name)).collect();
        assert_eq!(
            found,
            [("hangul", "Korean (Hangul)"), ("odd", "Other (odd)")]
        );
        assert!(command.is_none());
        let (list, command) =
            read(r#"<component><engines exec="/usr/libexec/engine --xml"/></component>"#);
        assert!(list.is_empty());
        assert_eq!(command.as_deref(), Some("/usr/libexec/engine --xml"));
        for broken in ["", "<component/>", "<component><engines>", "plain text"] {
            let (list, command) = read(broken);
            assert!(list.is_empty() && command.is_none());
        }
    }

    #[test]
    fn a_language_method_comes_before_generic_engines() {
        let generic = r#"<engines><engine><name>m17n:zh:pinyin</name><language>zh</language>
            <longname>zh-pinyin (m17n)</longname><rank>1</rank></engine>
            <engine><name>m17n:de:x</name><language>de</language>
            <longname>a (m17n)</longname></engine></engines>"#;
        let catalog = catalog("", &[generic, PINYIN]);
        assert_eq!(first(&catalog, "pinyin"), ibus("libpinyin"));
        assert_eq!(first(&catalog, "chinese"), ibus("libpinyin"));
        assert_eq!(first(&catalog, "german"), xkb("de"));
    }

    #[test]
    fn duplicates_and_missing_files_are_harmless() {
        let (names, locale) = (names(), Locale::parse(""));
        let mut entries = layouts(XKB, false, &names, &locale);
        let count = entries.len();
        entries.extend(layouts(XKB, true, &names, &locale));
        entries.extend(layouts("", true, &names, &locale));
        let catalog = Catalog::new(entries, &names, &locale);
        let layouts = catalog.entries.iter().filter(|e| e.kind == Kind::Layout);
        assert_eq!(layouts.count(), count);
        // Without name tables the descriptions still work.
        let bare = layouts_without_names();
        assert_eq!(first(&bare, "german"), xkb("de"));
        assert_eq!(bare.get(&xkb("de")).unwrap().detail, "");
        assert_eq!(first(&bare, "pinyin"), ibus("libpinyin"));
    }

    fn layouts_without_names() -> Catalog {
        let (names, locale) = (Names::parse("", "{}"), Locale::parse("da_DK"));
        Catalog::new(layouts(XKB, false, &names, &locale), &names, &locale)
    }

    /// The real data of this system, if present.
    #[test]
    fn installed_rules_cover_common_layouts() {
        let Ok(xml) = fs::read_to_string(format!("{RULES}/evdev.xml")) else {
            return;
        };
        let (names, locale) = (Names::default(), Locale::parse(""));
        let mut entries = layouts(&xml, false, &names, &locale);
        assert!(entries.len() > 300, "{} layouts", entries.len());
        let extras = fs::read_to_string(format!("{RULES}/evdev.extras.xml"));
        entries.extend(layouts(&extras.unwrap_or_default(), true, &names, &locale));
        let catalog = Catalog::new(entries, &names, &locale);
        for id in [
            "us",
            "us+intl",
            "dk",
            "de+nodeadkeys",
            "gb",
            "fr",
            "cn",
            "jp",
            "ru",
        ] {
            assert!(catalog.works(&xkb(id)), "{id}");
        }
    }
}
