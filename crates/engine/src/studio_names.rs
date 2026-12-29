//! Curated machine names (`studioNames.ts`). A saved name is three word ids, so it reads in either language.
use alloc::{string::String, vec::Vec};
use brightboost_shared::{js::Value, string_enum};

string_enum! {
    /// The languages with a word pool. Vietnamese and Chinese use the English one for now.
    pub enum PoolLocale { En = "en", Es = "es" }
}
string_enum! {
    pub enum Word {
        Brave = "a1.brave",
        Little = "a1.little",
        Clever = "a1.clever",
        Curious = "a1.curious",
        Copper = "a2.copper",
        Sun = "a2.sun",
        Moon = "a2.moon",
        Star = "a2.star",
        Forge = "n.forge",
        Machine = "n.machine",
        Wheel = "n.wheel",
        Spark = "n.spark",
    }
}

use Word::{Brave, Clever, Copper, Curious, Forge, Little, Machine, Moon, Spark, Star, Sun, Wheel};

impl Word {
    #[must_use]
    pub const fn text(self, locale: PoolLocale) -> &'static str {
        let (en, es) = match self {
            Brave => ("Brave", "valiente"),
            Little => ("Little", "pequeña"),
            Clever => ("Clever", "ingeniosa"),
            Curious => ("Curious", "curiosa"),
            Copper => ("Copper", "de cobre"),
            Sun => ("Sun", "del sol"),
            Moon => ("Moon", "de la luna"),
            Star => ("Star", "de las estrellas"),
            Forge => ("Forge", "Fragua"),
            Machine => ("Machine", "Máquina"),
            Wheel => ("Wheel", "Rueda"),
            Spark => ("Spark", "Chispa"),
        };
        match locale {
            PoolLocale::En => en,
            PoolLocale::Es => es,
        }
    }
}

/// Two adjectives and a noun, drawn from one pool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NameSeed {
    pub adj1: Word,
    pub adj2: Word,
    pub noun: Word,
    pub pool_locale: PoolLocale,
}

/// First adjectives, second adjectives, nouns.
type Pool = [[Word; 3]; 3];

const fn pool(locale: PoolLocale) -> &'static Pool {
    match locale {
        PoolLocale::En => &[
            [Brave, Little, Clever],
            [Copper, Sun, Moon],
            [Forge, Machine, Wheel],
        ],
        PoolLocale::Es => &[
            [Curious, Little, Brave],
            [Star, Moon, Sun],
            [Spark, Wheel, Machine],
        ],
    }
}

/// Is this a language tag for Spanish? `es`, `ES`, `es-MX` and `es_419` are.
pub(crate) fn is_spanish(language: &str) -> bool {
    let primary = language.split(['-', '_']).next();
    primary.is_some_and(|primary| primary.eq_ignore_ascii_case("es"))
}

fn curated_locale(language: &str) -> PoolLocale {
    if is_spanish(language) {
        PoolLocale::Es
    } else {
        PoolLocale::En
    }
}

impl NameSeed {
    /// `isStudioNameSeed`, keeping what it read: these four fields, each word from its own pool.
    #[must_use]
    pub fn from_value(value: Option<&Value>) -> Option<Self> {
        let value = value?;
        let pool_locale = PoolLocale::from_value(value.get("poolLocale"))?;
        let word = |key, words: &[Word; 3]| {
            Word::from_value(value.get(key)).filter(|word| words.contains(word))
        };
        let [first, second, nouns] = pool(pool_locale);
        let seed = Self {
            adj1: word("adj1", first)?,
            adj2: word("adj2", second)?,
            noun: word("noun", nouns)?,
            pool_locale,
        };
        (value.fields()?.len() == 4).then_some(seed)
    }

    /// The saved JSON.
    #[must_use]
    pub fn to_value(self) -> Value {
        Value::object([
            ("adj1", Value::string(self.adj1.name())),
            ("adj2", Value::string(self.adj2.name())),
            ("noun", Value::string(self.noun.name())),
            ("poolLocale", Value::string(self.pool_locale.name())),
        ])
    }

    /// `renderStudioName`.
    #[must_use]
    pub fn render(self, language: &str) -> String {
        let locale = curated_locale(language);
        let order = match locale {
            PoolLocale::Es => [self.noun, self.adj1, self.adj2],
            PoolLocale::En => [self.adj1, self.adj2, self.noun],
        };
        order.map(|word| word.text(locale)).join(" ")
    }

    /// `newStudioName`: any name in the pool but `previous`. `random` is `Math.random()`, from 0 up to but not
    /// including 1; this crate has no randomness of its own.
    ///
    /// # Panics
    /// When `random` is outside that range.
    #[must_use]
    pub fn draw(language: &str, previous: Option<Self>, random: f64) -> Self {
        let pool_locale = curated_locale(language);
        let [first, second, nouns] = pool(pool_locale);
        let words = |seed: Self| (seed.adj1, seed.adj2, seed.noun);
        let mut choices = Vec::with_capacity(27);
        for &adj1 in first {
            for &adj2 in second {
                for &noun in nouns {
                    let seed = Self {
                        adj1,
                        adj2,
                        noun,
                        pool_locale,
                    };
                    if previous.map(words) != Some(words(seed)) {
                        choices.push(seed);
                    }
                }
            }
        }
        choices[(random * choices.len() as f64) as usize]
    }
}
