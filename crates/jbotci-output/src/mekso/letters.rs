//! The letter tables of CLL 17.2, 17.5 and 17.16–19.
//! Keep the spelling of each letter separate until a writer needs its glyph.

use bityzba::{invariant, new, requires};
use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

macro_rules! alphabet {
    ($kind:ident { $($name:ident => $glyph:literal),+ $(,)? }) => {
        #[invariant(true)]
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
        pub enum $kind { $($name),+ }
        impl $kind {
            pub const ALL: &'static [Self] = &[$(Self::$name),+];

            #[requires(true)]
            #[ensures(!ret.is_control())]
            pub fn glyph(self) -> char {
                match self { $(Self::$name => $glyph),+ }
            }
        }
    }
}

alphabet! { Latin {
    A => 'a',
    B => 'b',
    C => 'c',
    D => 'd',
    E => 'e',
    F => 'f',
    G => 'g',
    H => 'h',
    I => 'i',
    J => 'j',
    K => 'k',
    L => 'l',
    M => 'm',
    N => 'n',
    O => 'o',
    P => 'p',
    Q => 'q',
    R => 'r',
    S => 's',
    T => 't',
    U => 'u',
    V => 'v',
    W => 'w',
    X => 'x',
    Y => 'y',
    Z => 'z',
    Thorn => 'þ',
    Edh => 'ð',
}}
alphabet! { Greek {
    Alpha => 'α',
    Beta => 'β',
    Gamma => 'γ',
    Delta => 'δ',
    Epsilon => 'ε',
    Zeta => 'ζ',
    Eta => 'η',
    Theta => 'θ',
    Iota => 'ι',
    Kappa => 'κ',
    Lambda => 'λ',
    Mu => 'μ',
    Nu => 'ν',
    Xi => 'ξ',
    Omicron => 'ο',
    Pi => 'π',
    Rho => 'ρ',
    Sigma => 'σ',
    Tau => 'τ',
    Upsilon => 'υ',
    Phi => 'φ',
    Chi => 'χ',
    Psi => 'ψ',
    Omega => 'ω',
}}
alphabet! { Cyrillic {
    A => 'а',
    Be => 'б',
    Ve => 'в',
    Ghe => 'г',
    De => 'д',
    Ie => 'е',
    Zhe => 'ж',
    Ze => 'з',
    I => 'и',
    ShortI => 'й',
    Ka => 'к',
    El => 'л',
    Em => 'м',
    En => 'н',
    O => 'о',
    Pe => 'п',
    Er => 'р',
    Es => 'с',
    Te => 'т',
    U => 'у',
    Ef => 'ф',
    Ha => 'х',
    Tse => 'ц',
    Che => 'ч',
    Sha => 'ш',
    Shcha => 'щ',
    HardSign => 'ъ',
    Yeru => 'ы',
    SoftSign => 'ь',
    E => 'э',
    Yu => 'ю',
    Ya => 'я',
}}
alphabet! { Hebrew {
    Alef => 'א',
    Bet => 'ב',
    Gimel => 'ג',
    Dalet => 'ד',
    He => 'ה',
    Vav => 'ו',
    Zayin => 'ז',
    Het => 'ח',
    Tet => 'ט',
    Yod => 'י',
    Kaf => 'כ',
    Lamed => 'ל',
    Mem => 'מ',
    Nun => 'נ',
    Samekh => 'ס',
    Ayin => 'ע',
    Pe => 'פ',
    Tsadi => 'צ',
    Qof => 'ק',
    Resh => 'ר',
    Shin => 'ש',
    Tav => 'ת',
}}
alphabet! { Mark {
    Acute => '́',
    Grave => '̀',
    Circumflex => '̂',
    Tilde => '̃',
    Macron => '̄',
    Breve => '̆',
    Dot => '̇',
    Diaeresis => '̈',
    Ring => '̊',
    Cedilla => '̧',
    DoubleAcute => '̋',
    Ogonek => '̨',
    Caron => '̌',
    Rough => '̔',
    Smooth => '̓',
    Dagesh => 'ּ',
    Hiriq => 'ִ',
    Tsere => 'ֵ',
    Segol => 'ֶ',
    Kubutz => 'ֻ',
    Kamatz => 'ָ',
    Patach => 'ַ',
    Sheva => 'ְ',
    Holam => 'ֹ',
    Shuruk => 'ּ',
}}
impl Greek {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn tex(self, upper: bool) -> &'static str {
        let (lower, capital) = match self {
            Self::Alpha => ("\\alpha", "A"),
            Self::Beta => ("\\beta", "B"),
            Self::Gamma => ("\\gamma", "\\Gamma"),
            Self::Delta => ("\\delta", "\\Delta"),
            Self::Epsilon => ("\\epsilon", "E"),
            Self::Zeta => ("\\zeta", "Z"),
            Self::Eta => ("\\eta", "H"),
            Self::Theta => ("\\theta", "\\Theta"),
            Self::Iota => ("\\iota", "I"),
            Self::Kappa => ("\\kappa", "K"),
            Self::Lambda => ("\\lambda", "\\Lambda"),
            Self::Mu => ("\\mu", "M"),
            Self::Nu => ("\\nu", "N"),
            Self::Xi => ("\\xi", "\\Xi"),
            Self::Omicron => ("o", "O"),
            Self::Pi => ("\\pi", "\\Pi"),
            Self::Rho => ("\\rho", "P"),
            Self::Sigma => ("\\sigma", "\\Sigma"),
            Self::Tau => ("\\tau", "T"),
            Self::Upsilon => ("\\upsilon", "\\Upsilon"),
            Self::Phi => ("\\varphi", "\\Phi"),
            Self::Chi => ("\\chi", "X"),
            Self::Psi => ("\\psi", "\\Psi"),
            Self::Omega => ("\\omega", "\\Omega"),
        };
        if upper { capital } else { lower }
    }
}
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Alphabet {
    #[default]
    Latin,
    Greek,
    Cyrillic,
    Hebrew,
}

#[invariant(::Hebrew(..) => true)]
#[invariant(::Cyrillic(..) => true)]
#[invariant(::Greek(..) => true)]
#[invariant(::Latin(..) => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Base {
    Latin(Latin),
    Greek(Greek),
    Cyrillic(Cyrillic),
    Hebrew(Hebrew),
    Apostrophe,
    Aleph,
}

#[invariant(::Mark(..) => true)]
#[invariant(::Letter(..) => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Assignment {
    Letter(Base),
    Mark(Mark),
}

#[invariant(::Bu(..) => true)]
#[invariant(::Gismu(..) => true)]
#[invariant(::Name(..) => true)]
#[invariant(::By(..) => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key<'a> {
    By(jbotci_morphology::Cmavo),
    Bu(jbotci_morphology::Cmavo),
    Name(&'a str),
    Gismu(&'a str),
}

#[requires(true)]
#[ensures(true)]
pub fn lookup(alphabet: Alphabet, key: Key<'_>) -> Option<Assignment> {
    use Assignment::{Letter, Mark as Accent};
    use Key::*;
    use jbotci_morphology::Cmavo as C;
    Some(match (alphabet, key) {
        (Alphabet::Latin, Bu(C::A)) => Letter(Base::Latin(Latin::A)),
        (Alphabet::Latin, By(C::By)) => Letter(Base::Latin(Latin::B)),
        (Alphabet::Latin, By(C::Cy)) => Letter(Base::Latin(Latin::C)),
        (Alphabet::Latin, By(C::Dy)) => Letter(Base::Latin(Latin::D)),
        (Alphabet::Latin, Bu(C::E)) => Letter(Base::Latin(Latin::E)),
        (Alphabet::Latin, By(C::Fy)) => Letter(Base::Latin(Latin::F)),
        (Alphabet::Latin, By(C::Gy)) => Letter(Base::Latin(Latin::G)),
        (Alphabet::Latin, Bu(C::Yhy)) => Letter(Base::Latin(Latin::H)),
        (Alphabet::Latin, Bu(C::I)) => Letter(Base::Latin(Latin::I)),
        (Alphabet::Latin, By(C::Jy)) => Letter(Base::Latin(Latin::J)),
        (Alphabet::Latin, By(C::Ky)) => Letter(Base::Latin(Latin::K)),
        (Alphabet::Latin, By(C::Ly)) => Letter(Base::Latin(Latin::L)),
        (Alphabet::Latin, By(C::My)) => Letter(Base::Latin(Latin::M)),
        (Alphabet::Latin, By(C::Ny)) => Letter(Base::Latin(Latin::N)),
        (Alphabet::Latin, Bu(C::O)) => Letter(Base::Latin(Latin::O)),
        (Alphabet::Latin, By(C::Py)) => Letter(Base::Latin(Latin::P)),
        (Alphabet::Latin, Bu(C::Ky)) => Letter(Base::Latin(Latin::Q)),
        (Alphabet::Latin, By(C::Ry)) => Letter(Base::Latin(Latin::R)),
        (Alphabet::Latin, By(C::Sy)) => Letter(Base::Latin(Latin::S)),
        (Alphabet::Latin, By(C::Ty)) => Letter(Base::Latin(Latin::T)),
        (Alphabet::Latin, Bu(C::U)) => Letter(Base::Latin(Latin::U)),
        (Alphabet::Latin, By(C::Vy)) => Letter(Base::Latin(Latin::V)),
        (Alphabet::Latin, Bu(C::Vy)) => Letter(Base::Latin(Latin::W)),
        (Alphabet::Latin, By(C::Xy)) => Letter(Base::Latin(Latin::X)),
        (Alphabet::Latin, Bu(C::Y)) => Letter(Base::Latin(Latin::Y)),
        (Alphabet::Latin, By(C::Zy)) => Letter(Base::Latin(Latin::Z)),
        (Alphabet::Latin, Bu(C::Ty)) => Letter(Base::Latin(Latin::Thorn)),
        (Alphabet::Latin, Bu(C::Dy)) => Letter(Base::Latin(Latin::Edh)),
        (Alphabet::Latin, By(C::Yhy)) => Letter(Base::Apostrophe),
        (_, Name("alfas")) | (Alphabet::Greek, Bu(C::A)) => Letter(Base::Greek(Greek::Alpha)),
        (_, Name("betas")) | (Alphabet::Greek, By(C::By)) => Letter(Base::Greek(Greek::Beta)),
        (_, Name("gamas")) | (Alphabet::Greek, By(C::Gy)) => Letter(Base::Greek(Greek::Gamma)),
        (_, Name("deltas")) | (Alphabet::Greek, By(C::Dy)) => Letter(Base::Greek(Greek::Delta)),
        (_, Name("épsilon")) | (Alphabet::Greek, Bu(C::E)) => Letter(Base::Greek(Greek::Epsilon)),
        (_, Name("zetas")) | (Alphabet::Greek, By(C::Zy)) => Letter(Base::Greek(Greek::Zeta)),
        (_, Name("etas")) | (Alphabet::Greek, Bu(C::Ehe)) => Letter(Base::Greek(Greek::Eta)),
        (_, Name("tetas")) | (Alphabet::Greek, Bu(C::Ty)) => Letter(Base::Greek(Greek::Theta)),
        (_, Name("ĭotas")) | (Alphabet::Greek, Bu(C::I)) => Letter(Base::Greek(Greek::Iota)),
        (_, Name("kapas")) | (Alphabet::Greek, By(C::Ky)) => Letter(Base::Greek(Greek::Kappa)),
        (_, Name("lamdas")) | (Alphabet::Greek, By(C::Ly)) => Letter(Base::Greek(Greek::Lambda)),
        (_, Name("mus")) | (Alphabet::Greek, By(C::My)) => Letter(Base::Greek(Greek::Mu)),
        (_, Name("nus")) | (Alphabet::Greek, By(C::Ny)) => Letter(Base::Greek(Greek::Nu)),
        (_, Name("ksis")) => Letter(Base::Greek(Greek::Xi)),
        (_, Name("ómikron")) | (Alphabet::Greek, Bu(C::O)) => Letter(Base::Greek(Greek::Omicron)),
        (_, Name("pis")) | (Alphabet::Greek, By(C::Py)) => Letter(Base::Greek(Greek::Pi)),
        (_, Name("ros")) | (Alphabet::Greek, By(C::Ry)) => Letter(Base::Greek(Greek::Rho)),
        (_, Name("sigmas")) | (Alphabet::Greek, By(C::Sy)) => Letter(Base::Greek(Greek::Sigma)),
        (_, Name("taŭs")) | (Alphabet::Greek, By(C::Ty)) => Letter(Base::Greek(Greek::Tau)),
        (_, Name("úpsilon")) | (Alphabet::Greek, Bu(C::U)) => Letter(Base::Greek(Greek::Upsilon)),
        (_, Name("fis")) | (Alphabet::Greek, Bu(C::Py)) => Letter(Base::Greek(Greek::Phi)),
        (_, Name("xis")) | (Alphabet::Greek, Bu(C::Ky)) => Letter(Base::Greek(Greek::Chi)),
        (_, Name("psis")) => Letter(Base::Greek(Greek::Psi)),
        (_, Name("omegas")) | (Alphabet::Greek, Bu(C::Oho)) => Letter(Base::Greek(Greek::Omega)),
        (_, Name("az")) | (Alphabet::Cyrillic, Bu(C::A)) => Letter(Base::Cyrillic(Cyrillic::A)),
        (_, Name("buk")) | (Alphabet::Cyrillic, By(C::By)) => Letter(Base::Cyrillic(Cyrillic::Be)),
        (_, Name("ved")) | (Alphabet::Cyrillic, By(C::Vy)) => Letter(Base::Cyrillic(Cyrillic::Ve)),
        (_, Name("glagol")) | (Alphabet::Cyrillic, By(C::Gy)) => {
            Letter(Base::Cyrillic(Cyrillic::Ghe))
        }
        (_, Name("dobr")) | (Alphabet::Cyrillic, By(C::Dy)) => Letter(Base::Cyrillic(Cyrillic::De)),
        (_, Name("ĭest")) | (Alphabet::Cyrillic, Bu(C::E)) => Letter(Base::Cyrillic(Cyrillic::Ie)),
        (_, Name("jivet")) | (Alphabet::Cyrillic, By(C::Jy)) => {
            Letter(Base::Cyrillic(Cyrillic::Zhe))
        }
        (_, Name("zemlis")) | (Alphabet::Cyrillic, By(C::Zy)) => {
            Letter(Base::Cyrillic(Cyrillic::Ze))
        }
        (_, Name("ijes")) | (Alphabet::Cyrillic, Bu(C::I)) => Letter(Base::Cyrillic(Cyrillic::I)),
        (_, Name("itord")) => Letter(Base::Cyrillic(Cyrillic::ShortI)),
        (_, Name("kak")) | (Alphabet::Cyrillic, By(C::Ky)) => Letter(Base::Cyrillic(Cyrillic::Ka)),
        (_, Name("liĭud")) | (Alphabet::Cyrillic, By(C::Ly)) => {
            Letter(Base::Cyrillic(Cyrillic::El))
        }
        (_, Name("myslit")) | (Alphabet::Cyrillic, By(C::My)) => {
            Letter(Base::Cyrillic(Cyrillic::Em))
        }
        (_, Name("nac")) | (Alphabet::Cyrillic, By(C::Ny)) => Letter(Base::Cyrillic(Cyrillic::En)),
        (_, Name("on")) | (Alphabet::Cyrillic, Bu(C::O)) => Letter(Base::Cyrillic(Cyrillic::O)),
        (_, Name("pokoĭs")) | (Alphabet::Cyrillic, By(C::Py)) => {
            Letter(Base::Cyrillic(Cyrillic::Pe))
        }
        (_, Name("rtsis")) | (Alphabet::Cyrillic, By(C::Ry)) => {
            Letter(Base::Cyrillic(Cyrillic::Er))
        }
        (_, Name("slov")) | (Alphabet::Cyrillic, By(C::Sy)) => Letter(Base::Cyrillic(Cyrillic::Es)),
        (_, Name("tyverd")) | (Alphabet::Cyrillic, By(C::Ty)) => {
            Letter(Base::Cyrillic(Cyrillic::Te))
        }
        (_, Name("uk")) | (Alphabet::Cyrillic, Bu(C::U)) => Letter(Base::Cyrillic(Cyrillic::U)),
        (_, Name("frt")) | (Alphabet::Cyrillic, By(C::Fy)) => Letter(Base::Cyrillic(Cyrillic::Ef)),
        (_, Name("xer")) | (Alphabet::Cyrillic, By(C::Xy)) => Letter(Base::Cyrillic(Cyrillic::Ha)),
        (_, Name("tsis")) | (Alphabet::Cyrillic, Name("tsys")) => {
            Letter(Base::Cyrillic(Cyrillic::Tse))
        }
        (_, Name("tcrv")) | (Alphabet::Cyrillic, Name("tcys")) => {
            Letter(Base::Cyrillic(Cyrillic::Che))
        }
        (_, Name("cas")) | (Alphabet::Cyrillic, By(C::Cy)) => Letter(Base::Cyrillic(Cyrillic::Sha)),
        (_, Name("ctas")) | (Alphabet::Cyrillic, Name("ctcys")) => {
            Letter(Base::Cyrillic(Cyrillic::Shcha))
        }
        (_, Name("ĭer")) | (Alphabet::Cyrillic, Gismu("jdári")) => {
            Letter(Base::Cyrillic(Cyrillic::HardSign))
        }
        (_, Name("ĭerys")) | (Alphabet::Cyrillic, Bu(C::Y)) => {
            Letter(Base::Cyrillic(Cyrillic::Yeru))
        }
        (_, Name("ĭerik")) | (Alphabet::Cyrillic, Gismu("ránti")) => {
            Letter(Base::Cyrillic(Cyrillic::SoftSign))
        }
        (_, Name("ecarn")) => Letter(Base::Cyrillic(Cyrillic::E)),
        (_, Name("ĭus")) | (Alphabet::Cyrillic, Bu(C::Iu)) => Letter(Base::Cyrillic(Cyrillic::Yu)),
        (_, Name("ĭas")) | (Alphabet::Cyrillic, Bu(C::Ia)) => Letter(Base::Cyrillic(Cyrillic::Ya)),
        (_, Name("alef")) => Letter(Base::Hebrew(Hebrew::Alef)),
        (_, Name("bet")) | (Alphabet::Hebrew, By(C::By)) => Letter(Base::Hebrew(Hebrew::Bet)),
        (_, Name("gimel")) | (Alphabet::Hebrew, By(C::Gy)) => Letter(Base::Hebrew(Hebrew::Gimel)),
        (_, Name("daled")) | (Alphabet::Hebrew, By(C::Dy)) => Letter(Base::Hebrew(Hebrew::Dalet)),
        (_, Name("xex")) | (Alphabet::Hebrew, By(C::Yhy)) => Letter(Base::Hebrew(Hebrew::He)),
        (_, Name("vav")) | (Alphabet::Hebrew, By(C::Vy)) => Letter(Base::Hebrew(Hebrew::Vav)),
        (_, Name("zaĭin")) | (Alphabet::Hebrew, By(C::Zy)) => Letter(Base::Hebrew(Hebrew::Zayin)),
        (_, Name("xet")) | (Alphabet::Hebrew, Bu(C::Xy)) => Letter(Base::Hebrew(Hebrew::Het)),
        (_, Name("tet")) | (Alphabet::Hebrew, Bu(C::Ty)) => Letter(Base::Hebrew(Hebrew::Tet)),
        (_, Name("ĭud")) => Letter(Base::Hebrew(Hebrew::Yod)),
        (_, Name("kaf")) | (Alphabet::Hebrew, By(C::Ky)) => Letter(Base::Hebrew(Hebrew::Kaf)),
        (_, Name("lamed")) | (Alphabet::Hebrew, By(C::Ly)) => Letter(Base::Hebrew(Hebrew::Lamed)),
        (_, Name("mem")) | (Alphabet::Hebrew, By(C::My)) => Letter(Base::Hebrew(Hebrew::Mem)),
        (_, Name("nun")) | (Alphabet::Hebrew, By(C::Ny)) => Letter(Base::Hebrew(Hebrew::Nun)),
        (_, Name("samex")) => Letter(Base::Hebrew(Hebrew::Samekh)),
        (_, Name("aĭin")) => Letter(Base::Hebrew(Hebrew::Ayin)),
        (_, Name("pex")) | (Alphabet::Hebrew, By(C::Py)) => Letter(Base::Hebrew(Hebrew::Pe)),
        (_, Name("tsadik")) => Letter(Base::Hebrew(Hebrew::Tsadi)),
        (_, Name("kuf")) | (Alphabet::Hebrew, Bu(C::Ky)) => Letter(Base::Hebrew(Hebrew::Qof)),
        (_, Name("rec")) | (Alphabet::Hebrew, By(C::Ry)) => Letter(Base::Hebrew(Hebrew::Resh)),
        (_, Name("cin")) | (Alphabet::Hebrew, By(C::Cy)) => Letter(Base::Hebrew(Hebrew::Shin)),
        (_, Name("taf")) | (Alphabet::Hebrew, By(C::Ty)) => Letter(Base::Hebrew(Hebrew::Tav)),
        (_, Name("akut")) | (_, Name("pritygal")) => Accent(Mark::Acute),
        (_, Name("grav")) | (_, Name("zulgal")) => Accent(Mark::Grave),
        (_, Name("cirkumfleks")) | (_, Name("midgal")) => Accent(Mark::Circumflex),
        (_, Name("tildes")) => Accent(Mark::Tilde),
        (_, Name("makron")) => Accent(Mark::Macron),
        (_, Name("brevis")) => Accent(Mark::Breve),
        (_, Name("gapmoc")) => Accent(Mark::Dot),
        (_, Name("relmoc")) => Accent(Mark::Diaeresis),
        (_, Name("gapyjin")) => Accent(Mark::Ring),
        (_, Name("sedilas")) => Accent(Mark::Cedilla),
        (_, Name("re'akut")) => Accent(Mark::DoubleAcute),
        (_, Name("ogonek")) => Accent(Mark::Ogonek),
        (_, Name("xatcek")) => Accent(Mark::Caron),
        (_, Name("daseĭas")) | (Alphabet::Greek, By(C::Yhy)) => Accent(Mark::Rough),
        (_, Name("psiles")) | (Alphabet::Greek, Gismu("xútla")) => Accent(Mark::Smooth),
        (_, Name("dagéc")) => Accent(Mark::Dagesh),
        (_, Name("xirik")) | (Alphabet::Hebrew, Bu(C::I)) => Accent(Mark::Hiriq),
        (_, Name("tseĭrex")) | (Alphabet::Hebrew, Bu(C::Ei)) => Accent(Mark::Tsere),
        (_, Name("segól")) | (Alphabet::Hebrew, Bu(C::E)) => Accent(Mark::Segol),
        (_, Name("kubuts")) | (Alphabet::Hebrew, Bu(C::U)) => Accent(Mark::Kubutz),
        (_, Name("kamats")) | (Alphabet::Hebrew, Bu(C::A)) => Accent(Mark::Kamatz),
        (_, Name("patax")) | (Alphabet::Hebrew, Bu(C::Aha)) => Accent(Mark::Patach),
        (_, Name("cyvás")) | (Alphabet::Hebrew, Bu(C::Y)) => Accent(Mark::Sheva),
        (_, Name("xolem")) | (Alphabet::Hebrew, Bu(C::O)) => Accent(Mark::Holam),
        (_, Name("curuk")) | (Alphabet::Hebrew, Bu(C::Uhu)) => Accent(Mark::Shuruk),
        _ => return None,
    })
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Join {
    Fi,
    Ae,
    Ij,
    Eszett,
}

#[invariant(::Joined(..) => true)]
#[invariant(::Simple(..) => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Stem {
    Simple(Base),
    Joined(Join),
}

#[invariant(!*upper || !matches!(stem, Stem::Simple(Base::Hebrew(_) | Base::Aleph | Base::Apostrophe) | Stem::Joined(Join::Fi)))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cased {
    pub stem: Stem,
    pub upper: bool,
}

impl Cased {
    #[requires(true)]
    #[ensures(true)]
    pub fn simple(base: Base, upper: bool) -> Self {
        new!(Cased {
            stem: Stem::Simple(base),
            upper: upper && !matches!(base, Base::Hebrew(_) | Base::Aleph | Base::Apostrophe)
        })
    }
    #[requires(true)]
    #[ensures(!ret.is_control())]
    pub fn glyph(&self) -> char {
        let lower = match self.stem {
            Stem::Simple(Base::Latin(x)) => x.glyph(),
            Stem::Simple(Base::Greek(x)) => x.glyph(),
            Stem::Simple(Base::Cyrillic(x)) => x.glyph(),
            Stem::Simple(Base::Hebrew(x)) => x.glyph(),
            Stem::Simple(Base::Apostrophe) => '\'',
            Stem::Simple(Base::Aleph) => 'ℵ',
            Stem::Joined(Join::Fi) => 'ﬁ',
            Stem::Joined(Join::Ae) => 'æ',
            Stem::Joined(Join::Ij) => 'ĳ',
            Stem::Joined(Join::Eszett) => return if self.upper { 'ẞ' } else { 'ß' },
        };
        if self.upper {
            lower.to_uppercase().next().unwrap()
        } else {
            lower
        }
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Position {
    Inside,
    Below,
    Above,
}

impl Mark {
    #[requires(true)]
    #[ensures(true)]
    pub fn position(self) -> Position {
        use Mark::*;
        match self {
            Dagesh | Shuruk => Position::Inside,
            Hiriq | Tsere | Segol | Kubutz | Kamatz | Patach | Sheva | Cedilla | Ogonek => {
                Position::Below
            }
            _ => Position::Above,
        }
    }
    #[requires(true)]
    #[ensures(true)]
    pub fn fits(self, stem: Stem) -> bool {
        use Mark::*;
        match self {
            Rough | Smooth => matches!(stem, Stem::Simple(Base::Greek(_))),
            Shuruk => stem == Stem::Simple(Base::Hebrew(Hebrew::Vav)),
            Dagesh | Hiriq | Tsere | Segol | Kubutz | Kamatz | Patach | Sheva | Holam => {
                matches!(stem, Stem::Simple(Base::Hebrew(_)))
            }
            _ => !matches!(stem, Stem::Simple(Base::Aleph | Base::Apostrophe)),
        }
    }
}

#[invariant(::Marked {base,marks} => !marks.is_empty() && marks.len()<=3 && marks.iter().all(|mark| mark.fits(base.stem)) && marks.windows(2).all(|p|p[0].position()<p[1].position()))]
#[invariant(::Single(..) => true)]
#[invariant(::Group(items) => items.len()>=2)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Letter {
    Single(Cased),
    Marked { base: Cased, marks: Vec<Mark> },
    Group(Vec<Cased>),
}

impl Letter {
    #[requires(true)]
    #[ensures(output.len()>old(output.len()))]
    pub fn append_to(&self, output: &mut String) {
        match self.as_data() {
            LetterData::Single(x) => output.push(x.glyph()),
            LetterData::Marked { base, marks } => output.extend(
                std::iter::once(base.glyph())
                    .chain(marks.iter().map(|m| m.glyph()))
                    .nfc(),
            ),
            LetterData::Group(items) => output.extend(items.iter().map(Cased::glyph)),
        }
    }
}

#[invariant(::Letter(..) => true)]
#[invariant(::Digit(d) => d.is_ascii_digit())]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Continuation {
    Letter(Letter),
    Digit(char),
}

#[invariant(!spelling.is_empty() && spelling.iter().all(|s|super::model::literal_part_is_valid(s)))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Name {
    pub first: Letter,
    pub rest: Vec<Continuation>,
    pub spelling: Vec<String>,
}

/// Upright letters used by the calculus notation.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CalculusLetter {
    Differential,
    Derivative,
}

impl CalculusLetter {
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn text(self) -> &'static str {
        match self {
            Self::Differential => "d",
            Self::Derivative => "D",
        }
    }
}

/// Meanings already claimed by mathematical notation in the display.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReservedNotation {
    Pi,
    Phi,
    Exponential,
    Imaginary,
    Aleph,
    Infinity,
    Hexadecimal,
    Logarithm,
    Differential,
    Derivative,
}

impl ReservedNotation {
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn for_text(text: &str) -> Option<Self> {
        match text {
            "π" => Some(Self::Pi),
            "φ" => Some(Self::Phi),
            "e" => Some(Self::Exponential),
            "i" => Some(Self::Imaginary),
            "ℵ" => Some(Self::Aleph),
            "∞" => Some(Self::Infinity),
            "log" => Some(Self::Logarithm),
            text if text == CalculusLetter::Differential.text() => Some(Self::Differential),
            text if text == CalculusLetter::Derivative.text() => Some(Self::Derivative),
            _ if !text.is_empty()
                && text
                    .chars()
                    .all(|ch| ch.is_ascii_digit() || matches!(ch, 'A'..='F')) =>
            {
                Some(Self::Hexadecimal)
            }
            _ => None,
        }
    }
}

impl Name {
    /// A complete name keeps its source words when its glyph can name
    /// another supported meaning or erase a compound boundary.
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn needs_words(&self) -> bool {
        // A single Latin letter is italic; numeral digits and constants e,
        // i and D are upright. Multi-letter names are upright in the writers.
        let italic_latin = self.rest.is_empty()
            && matches!(
                self.first.as_data(),
                LetterData::Single(base) if matches!(base.stem, Stem::Simple(Base::Latin(_)))
            );
        if matches!(
            ReservedNotation::for_text(&self.text()),
            Some(
                ReservedNotation::Pi
                    | ReservedNotation::Phi
                    | ReservedNotation::Aleph
                    | ReservedNotation::Infinity
            )
        ) || (!italic_latin
            && matches!(
                ReservedNotation::for_text(&self.text()),
                Some(
                    ReservedNotation::Hexadecimal
                        | ReservedNotation::Logarithm
                        | ReservedNotation::Exponential
                        | ReservedNotation::Imaginary
                        | ReservedNotation::Differential
                        | ReservedNotation::Derivative
                )
            ))
        {
            return true;
        }
        let collides = |letter: &Letter| match letter.as_data() {
            LetterData::Group(_) => true,
            LetterData::Single(base) | LetterData::Marked { base, .. } => {
                ambiguous_greek_capital(*base)
            }
        };
        collides(&self.first)
            || self.rest.iter().any(|part| match part.as_data() {
                ContinuationData::Letter(letter) => collides(letter),
                ContinuationData::Digit(_) => false,
            })
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn text(&self) -> String {
        let mut text = String::new();
        self.first.append_to(&mut text);
        for part in &self.rest {
            match part.as_data() {
                ContinuationData::Letter(letter) => letter.append_to(&mut text),
                ContinuationData::Digit(d) => text.push(*d),
            }
        }
        text
    }
}

/// Greek capitals whose ASCII TeX spelling is a Latin letter share a sign.
#[requires(true)]
#[ensures(true)]
fn ambiguous_greek_capital(base: Cased) -> bool {
    if let Stem::Simple(Base::Greek(greek)) = base.stem {
        base.upper
            && greek.tex(true).len() == 1
            && greek.tex(true).as_bytes()[0].is_ascii_uppercase()
    } else {
        false
    }
}

/// A writer sees each base of a group, but the model keeps the group intact.
#[invariant(::Digit(..) => true)]
#[invariant(::Letter { .. } => true)]
pub(super) enum Item<'a> {
    Letter { base: &'a Cased, marks: &'a [Mark] },
    Digit(char),
    StartHebrew,
    EndHebrew,
}

impl Name {
    /// A digit or a letter of another alphabet ends a Hebrew run.
    /// A point belongs to its base and cannot start or end a run.
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn visit_display<E>(
        &self,
        mut emit: impl FnMut(Item<'_>) -> Result<(), E>,
    ) -> Result<(), E> {
        let mut hebrew = false;
        for entry in std::iter::once(None).chain(self.rest.iter().map(Some)) {
            let letter = match entry.map(Continuation::as_data) {
                None => &self.first,
                Some(ContinuationData::Letter(l)) => l,
                Some(ContinuationData::Digit(d)) => {
                    if hebrew {
                        emit(Item::EndHebrew)?;
                        hebrew = false;
                    }
                    emit(Item::Digit(*d))?;
                    continue;
                }
            };
            let (bases, marks) = letter.parts();
            for base in bases {
                let next = matches!(base.stem, Stem::Simple(Base::Hebrew(_)));
                if hebrew != next {
                    emit(if next {
                        Item::StartHebrew
                    } else {
                        Item::EndHebrew
                    })?;
                    hebrew = next;
                }
                emit(Item::Letter { base, marks })?;
            }
        }
        if hebrew {
            emit(Item::EndHebrew)?;
        }
        Ok(())
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub(super) fn mathml_text(&self) -> String {
        // In one mi, a digit can move before the preceding Hebrew run.
        // Separate that pair without inserting marks inside a Hebrew name.
        let mut text = String::new();
        let mut after_hebrew = false;
        self.visit_display(|item| {
            match item {
                Item::StartHebrew => {}
                Item::EndHebrew => after_hebrew = true,
                Item::Digit(d) => {
                    if after_hebrew {
                        text.push('\u{200e}');
                    }
                    text.push(d);
                    after_hebrew = false;
                }
                Item::Letter { base, marks } => {
                    after_hebrew = false;
                    text.extend(
                        std::iter::once(base.glyph())
                            .chain(marks.iter().map(|m| m.glyph()))
                            .nfc(),
                    );
                }
            }
            Ok::<_, std::convert::Infallible>(())
        })
        .unwrap();
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bityzba::try_new;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn worker_keeps_the_source_of_a_breve() {
        let short = new!(Letter::Single(Cased::simple(
            Base::Cyrillic(Cyrillic::ShortI),
            false
        )));
        let marked = new!(Letter::Marked {
            base: Cased::simple(Base::Cyrillic(Cyrillic::I), false),
            marks: vec![Mark::Breve],
        });
        let mut a = String::new();
        let mut b = String::new();
        short.append_to(&mut a);
        marked.append_to(&mut b);
        assert_eq!(a, "й");
        assert_eq!(a, b);
        assert_ne!(short, marked);
        for letter in [short, marked] {
            let json = serde_json::to_string(&letter).unwrap();
            assert_eq!(serde_json::from_str::<Letter>(&json).unwrap(), letter);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reject_invalid_letters() {
        let base = Cased::simple(Base::Hebrew(Hebrew::Bet), false);
        assert!(
            try_new!(Cased {
                stem: base.stem,
                upper: true
            })
            .is_err()
        );
        assert!(
            try_new!(Cased {
                stem: Stem::Joined(Join::Fi),
                upper: true
            })
            .is_err()
        );
        assert!(try_new!(Continuation::Digit('A')).is_err());
        assert!(try_new!(Letter::Group(vec![base])).is_err());
        for marks in [
            vec![],
            vec![Mark::Shuruk],
            vec![Mark::Smooth],
            vec![Mark::Hiriq, Mark::Dagesh],
            vec![Mark::Hiriq, Mark::Segol],
        ] {
            assert!(try_new!(Letter::Marked { base, marks }).is_err());
        }
        let base = Cased::simple(Base::Latin(Latin::A), false);
        assert!(
            try_new!(Letter::Marked {
                base,
                marks: vec![Mark::Holam]
            })
            .is_err()
        );
    }
}
impl Letter {
    #[requires(true)]
    #[ensures(!ret.0.is_empty() && ret.1.len()<=3)]
    pub(super) fn parts(&self) -> (&[Cased], &[Mark]) {
        match self.as_data() {
            LetterData::Single(x) => (std::slice::from_ref(x), &[]),
            LetterData::Marked { base, marks } => (std::slice::from_ref(base), marks),
            LetterData::Group(items) => (items, &[]),
        }
    }
}
