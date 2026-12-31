//! The assignments in CLL 17.16.

use bityzba::{invariant, new};
use jbotci_morphology::Cmavo;
use jbotci_process_table::ProcessTable;

#[invariant(::Simple(..) => true)]
#[invariant(::Bu(..) => true)]
#[derive(Clone, Copy)]
pub(super) enum GreekShort {
    Simple(Cmavo),
    Bu(Cmavo),
    FullName,
}

#[invariant(!name.is_empty() && lower != upper && !lower_tex.is_empty() && !upper_tex.is_empty())]
#[derive(Clone, Copy)]
pub(super) struct GreekLetter {
    pub name: &'static str,
    pub lower: char,
    pub upper: char,
    pub short: GreekShort,
    pub lower_tex: &'static str,
    pub upper_tex: &'static str,
}

use Cmavo::*;

pub(super) static GREEK: ProcessTable<Vec<GreekLetter>> = ProcessTable::new(|| {
    vec![
        new!(GreekLetter {
            name: "alfas",
            lower: 'α',
            upper: 'Α',
            short: GreekShort::Bu(A),
            lower_tex: "\\alpha",
            upper_tex: "A",
        }),
        new!(GreekLetter {
            name: "betas",
            lower: 'β',
            upper: 'Β',
            short: GreekShort::Simple(By),
            lower_tex: "\\beta",
            upper_tex: "B",
        }),
        new!(GreekLetter {
            name: "gamas",
            lower: 'γ',
            upper: 'Γ',
            short: GreekShort::Simple(Gy),
            lower_tex: "\\gamma",
            upper_tex: "\\Gamma",
        }),
        new!(GreekLetter {
            name: "deltas",
            lower: 'δ',
            upper: 'Δ',
            short: GreekShort::Simple(Dy),
            lower_tex: "\\delta",
            upper_tex: "\\Delta",
        }),
        new!(GreekLetter {
            name: "épsilon",
            lower: 'ε',
            upper: 'Ε',
            short: GreekShort::Bu(E),
            lower_tex: "\\epsilon",
            upper_tex: "E",
        }),
        new!(GreekLetter {
            name: "zetas",
            lower: 'ζ',
            upper: 'Ζ',
            short: GreekShort::Simple(Zy),
            lower_tex: "\\zeta",
            upper_tex: "Z",
        }),
        new!(GreekLetter {
            name: "etas",
            lower: 'η',
            upper: 'Η',
            short: GreekShort::Bu(Ehe),
            lower_tex: "\\eta",
            upper_tex: "H",
        }),
        new!(GreekLetter {
            name: "tetas",
            lower: 'θ',
            upper: 'Θ',
            short: GreekShort::Bu(Ty),
            lower_tex: "\\theta",
            upper_tex: "\\Theta",
        }),
        new!(GreekLetter {
            name: "ĭotas",
            lower: 'ι',
            upper: 'Ι',
            short: GreekShort::Bu(I),
            lower_tex: "\\iota",
            upper_tex: "I",
        }),
        new!(GreekLetter {
            name: "kapas",
            lower: 'κ',
            upper: 'Κ',
            short: GreekShort::Simple(Ky),
            lower_tex: "\\kappa",
            upper_tex: "K",
        }),
        new!(GreekLetter {
            name: "lamdas",
            lower: 'λ',
            upper: 'Λ',
            short: GreekShort::Simple(Ly),
            lower_tex: "\\lambda",
            upper_tex: "\\Lambda",
        }),
        new!(GreekLetter {
            name: "mus",
            lower: 'μ',
            upper: 'Μ',
            short: GreekShort::Simple(My),
            lower_tex: "\\mu",
            upper_tex: "M",
        }),
        new!(GreekLetter {
            name: "nus",
            lower: 'ν',
            upper: 'Ν',
            short: GreekShort::Simple(Ny),
            lower_tex: "\\nu",
            upper_tex: "N",
        }),
        new!(GreekLetter {
            name: "ksis",
            lower: 'ξ',
            upper: 'Ξ',
            short: GreekShort::FullName,
            lower_tex: "\\xi",
            upper_tex: "\\Xi",
        }),
        new!(GreekLetter {
            name: "ómikron",
            lower: 'ο',
            upper: 'Ο',
            short: GreekShort::Bu(O),
            lower_tex: "o",
            upper_tex: "O",
        }),
        new!(GreekLetter {
            name: "pis",
            lower: 'π',
            upper: 'Π',
            short: GreekShort::Simple(Py),
            lower_tex: "\\pi",
            upper_tex: "\\Pi",
        }),
        new!(GreekLetter {
            name: "ros",
            lower: 'ρ',
            upper: 'Ρ',
            short: GreekShort::Simple(Ry),
            lower_tex: "\\rho",
            upper_tex: "P",
        }),
        new!(GreekLetter {
            name: "sigmas",
            lower: 'σ',
            upper: 'Σ',
            short: GreekShort::Simple(Sy),
            lower_tex: "\\sigma",
            upper_tex: "\\Sigma",
        }),
        new!(GreekLetter {
            name: "taŭs",
            lower: 'τ',
            upper: 'Τ',
            short: GreekShort::Simple(Ty),
            lower_tex: "\\tau",
            upper_tex: "T",
        }),
        new!(GreekLetter {
            name: "úpsilon",
            lower: 'υ',
            upper: 'Υ',
            short: GreekShort::Bu(U),
            lower_tex: "\\upsilon",
            upper_tex: "\\Upsilon",
        }),
        new!(GreekLetter {
            name: "fis",
            lower: 'φ',
            upper: 'Φ',
            short: GreekShort::Bu(Py),
            lower_tex: "\\varphi",
            upper_tex: "\\Phi",
        }),
        new!(GreekLetter {
            name: "xis",
            lower: 'χ',
            upper: 'Χ',
            short: GreekShort::Bu(Ky),
            lower_tex: "\\chi",
            upper_tex: "X",
        }),
        new!(GreekLetter {
            name: "psis",
            lower: 'ψ',
            upper: 'Ψ',
            short: GreekShort::FullName,
            lower_tex: "\\psi",
            upper_tex: "\\Psi",
        }),
        new!(GreekLetter {
            name: "omegas",
            lower: 'ω',
            upper: 'Ω',
            short: GreekShort::Bu(Oho),
            lower_tex: "\\omega",
            upper_tex: "\\Omega",
        }),
    ]
});
