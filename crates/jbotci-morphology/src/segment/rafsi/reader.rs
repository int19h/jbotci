//! Structural name plans. Dictionary source qualification follows this stage.

use super::name::NameJointConvention;
use super::*;
use bityzba::contract_trait;

#[cfg(test)]
thread_local! {
    static NAME_PROPOSAL_WORK: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The letters that the extended-role test of the proposals copies.
    static NAME_ROLE_LETTERS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[invariant(pieces.len() >= 2)]
#[invariant(pieces.first().is_some_and(|piece| piece.start == 0))]
#[invariant(pieces.last().is_some_and(|piece| piece.hyphen_end == phonemes.len()))]
#[invariant(pieces.windows(2).all(|pair| pair[0].hyphen_end == pair[1].start))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnedRafsiPlan {
    pub phonemes: Vec<char>,
    pub pieces: Vec<RafsiLayout>,
    pub domain: RafsiDomain,
}

impl OwnedRafsiPlan {
    #[requires(true)]
    #[ensures(ret.domain == self.domain)]
    pub fn as_plan(&self) -> RafsiPlan<'_> {
        new!(RafsiPlan {
            phonemes: self.phonemes.as_slice(),
            pieces: self.pieces.as_slice(),
            domain: self.domain,
        })
    }

    #[cfg(test)]
    #[requires(true)]
    #[ensures(ret.as_ref().is_none_or(|parts| parts.len() >= self.pieces.len()))]
    pub(crate) fn parts(&self) -> Option<Vec<crate::LujvoPart>> {
        self.as_plan().parts()
    }
}

/// Recover intended roles from the morphology parser's exact part boundaries.
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|plan| plan.as_ref().is_none_or(|plan| plan.domain == RafsiDomain::Brivla)) || ret.is_err())]
pub fn brivla_rafsi_plan_from_word(
    word: &crate::Word,
    cancellation: &CancellationToken,
) -> Result<Option<OwnedRafsiPlan>, crate::MorphologyError> {
    let session = RafsiSpellingSession::new(cancellation);
    brivla_plan_from_word(word, &session)
}

#[requires(true)]
#[ensures(true)]
fn brivla_plan_from_word(
    word: &crate::Word,
    spelling: &RafsiSpellingSession<'_>,
) -> Result<Option<OwnedRafsiPlan>, crate::MorphologyError> {
    let Some(parts) = word.lujvo_parts() else {
        return Ok(None);
    };
    let mut phonemes = Vec::new();
    let mut pieces = Vec::new();
    let mut remaining = parts.iter().peekable();
    while let Some(part) = remaining.next() {
        let crate::LujvoPart::Rafsi(body) = part else {
            return Ok(None);
        };
        let body = crate::canonicalize_text(body.as_str());
        let start = phonemes.len();
        phonemes.extend(body.chars());
        let body_end = phonemes.len();
        let hyphen = if let Some(crate::LujvoPart::Hyphen(text)) = remaining.peek() {
            let text = crate::canonicalize_text(text.as_str());
            let Some(hyphen) = BondingHyphen::from_text(&text) else {
                return Ok(None);
            };
            phonemes.extend(text.chars());
            remaining.next();
            hyphen
        } else {
            BondingHyphen::None
        };
        let ordinary = ordinary_rafsi_form(&body);
        let kind = if remaining.peek().is_none() {
            match ordinary {
                Some(
                    kind @ (RafsiFormKind::Ccv
                    | RafsiFormKind::DiphthongCvv
                    | RafsiFormKind::ApostropheCvv
                    | RafsiFormKind::FinalGismu),
                ) => kind,
                _ => RafsiFormKind::FinalFuhivla,
            }
        } else {
            match hyphen {
                BondingHyphen::ApostropheY | BondingHyphen::ApostropheYApostrophe => {
                    RafsiFormKind::Extended {
                        kind: ExtendedRafsiKind::BrivlaHead,
                    }
                }
                BondingHyphen::Y | BondingHyphen::YApostrophe => match ordinary {
                    Some(kind @ (RafsiFormKind::Cvc | RafsiFormKind::Long)) => kind,
                    _ => RafsiFormKind::Extended {
                        kind: ExtendedRafsiKind::FuhivlaOnset,
                    },
                },
                _ => {
                    let Some(kind) = ordinary else {
                        return Ok(None);
                    };
                    kind
                }
            }
        };
        pieces.push(new!(RafsiLayout {
            start,
            body_end,
            hyphen_end: phonemes.len(),
            kind,
            constraint: NameHyphenConstraint::Generated,
        }));
    }
    if pieces.len() < 2 {
        return Ok(None);
    }
    let plan = new!(OwnedRafsiPlan {
        phonemes,
        pieces,
        domain: RafsiDomain::Brivla
    });
    // The word parser already proved these joint boundaries. Its input
    // relaxations, such as experimental mz, do not change construction rules.
    let view = plan.as_plan();
    let session = spelling.for_plan(view.phonemes);
    for (index, piece) in plan.pieces.iter().enumerate() {
        if session
            .recognize(&view.context(index), piece.kind)?
            .is_err()
        {
            return Ok(None);
        }
    }
    Ok(Some(plan))
}

/// Collect the structural name plans for test assertions.
#[cfg(test)]
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|plans| plans.iter().all(|plan| plan.domain == RafsiDomain::DirectName)) || ret.is_err())]
pub(crate) fn parse_name_rafsi_plans(
    text: &str,
    cancellation: &CancellationToken,
) -> Result<Vec<OwnedRafsiPlan>, crate::MorphologyError> {
    let text = crate::canonicalize_text(text);
    if !crate::lujvo::single_bare_word(&text, cancellation)?
        .is_some_and(|word| word.kind() == crate::WordKind::Cmevla)
    {
        return Ok(Vec::new());
    }
    let mut plans = Vec::new();
    find_name_rafsi_plan(&text, cancellation, |plan, _| {
        plans.push(new!(OwnedRafsiPlan {
            phonemes: plan.phonemes.to_vec(),
            pieces: plan.pieces.to_vec(),
            domain: plan.domain,
        }));
        None::<()>
    })?;
    Ok(plans)
}

/// Visit the direct plans of a spelling already parsed as one bare name.
/// Stop at the first result that the caller accepts.
#[requires(!text.is_empty())]
#[bityzba::expensive_requires(crate::canonicalize_text(text) == text)]
#[ensures(true)]
pub fn find_name_rafsi_plan<T>(
    text: &str,
    cancellation: &CancellationToken,
    accept: impl FnMut(&RafsiPlan<'_>, &RecognizedRafsi<'_>) -> Option<T>,
) -> Result<Option<T>, crate::MorphologyError> {
    let session = RafsiSpellingSession::new(cancellation);
    find_name_plan(text, &session, accept)
}

impl RafsiSpellingSession<'_> {
    #[requires(true)]
    #[ensures(true)]
    pub fn brivla_plan_from_word(
        &self,
        word: &crate::Word,
    ) -> Result<Option<OwnedRafsiPlan>, crate::MorphologyError> {
        brivla_plan_from_word(word, self)
    }

    #[requires(!text.is_empty())]
    #[bityzba::expensive_requires(crate::canonicalize_text(text) == text)]
    #[ensures(true)]
    pub fn find_name_plan<T>(
        &self,
        text: &str,
        accept: impl FnMut(&RafsiPlan<'_>, &RecognizedRafsi<'_>) -> Option<T>,
    ) -> Result<Option<T>, crate::MorphologyError> {
        find_name_plan(text, self, accept)
    }
}

/// The source rules of a dictionary-backed name search, one piece at a time.
///
/// `RafsiSpellingSession::find_qualified_name_plan` relies on one property
/// of an implementation: each decision reads only the piece that it receives
/// and the fixed spelling, never the earlier pieces of the path. A plan is
/// then accepted exactly when each of its pieces is accepted, and the search
/// can skip a layout whose continuations it already tried.
#[contract_trait]
pub trait NamePiecePolicy {
    /// What an accepted final piece gives the winner.
    type Final;

    /// A test of a layout before its recognition. It answers `false` only
    /// for a layout whose recognized piece the policy refuses, so the search
    /// can skip the recognition of that layout.
    #[requires(layout.hyphen_end <= phonemes.len())]
    #[ensures(true)]
    fn admits(&mut self, phonemes: &[char], layout: &RafsiLayout) -> bool;

    /// The decision for a recognized piece that another piece follows.
    #[requires(layout.hyphen_end < phonemes.len())]
    #[requires(piece.body().len() == layout.body_end - layout.start && piece.kind() == layout.kind)]
    #[ensures(true)]
    fn accepts_nonfinal(
        &mut self,
        phonemes: &[char],
        layout: &RafsiLayout,
        piece: &RecognizedRafsi<'_>,
    ) -> Result<bool, crate::MorphologyError>;

    /// The decision for the recognized final piece.
    #[requires(layout.hyphen_end == phonemes.len())]
    #[requires(matches!(piece.proof(), RafsiProof::NameFinal { .. }))]
    #[requires(piece.body().len() == layout.body_end - layout.start && piece.kind() == layout.kind)]
    #[ensures(true)]
    fn accepts_final(
        &mut self,
        phonemes: &[char],
        layout: &RafsiLayout,
        piece: &RecognizedRafsi<'_>,
    ) -> Result<Option<Self::Final>, crate::MorphologyError>;
}

impl RafsiSpellingSession<'_> {
    /// The first direct plan of a spelling already parsed as one bare name
    /// whose pieces `policy` accepts, in the order of `find_name_plan`.
    ///
    /// `winner` receives that plan and the decision for its final piece. The
    /// result is the same plan that `find_name_plan` gives to a callback that
    /// accepts a plan exactly when `policy` accepts each of its pieces. The
    /// search builds no plan before it finds the winner, and it never tries
    /// the continuations of one layout twice, so its work is linear in the
    /// length of the spelling when each decision of `policy` has a bounded
    /// cost.
    #[requires(!text.is_empty())]
    #[bityzba::expensive_requires(crate::canonicalize_text(text) == text)]
    #[ensures(true)]
    pub fn find_qualified_name_plan<P: NamePiecePolicy, T>(
        &self,
        text: &str,
        policy: &mut P,
        winner: impl FnOnce(&RafsiPlan<'_>, P::Final) -> T,
    ) -> Result<Option<T>, crate::MorphologyError> {
        let chars = text_chars(text);
        let session = self.for_plan(&chars);
        let search = NamePlanSearch::new(session);
        find_qualified_name_plan(&search, policy, winner)
    }
}

/// A layout of the name search: its start and its index among the proposals
/// at that start. The proposals at one start never change during a search.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct NameLayoutId {
    start: usize,
    index: usize,
}

/// What the qualified search knows about a nonfinal layout.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NameLayoutMark {
    /// The policy accepts the piece. Its continuations are not yet tried.
    Accepted,
    /// The policy refuses the piece, or no continuation after it reaches an
    /// accepted final piece. Both facts depend on the layout alone.
    Dead,
}

/// One state of the qualified search: the proposals at `start` and the
/// next one to try. `entered_by` is the layout that ends at `start`, or
/// `None` at the root.
#[invariant(*cursor <= proposals.len())]
#[invariant(proposals.iter().all(|proposal| proposal.start == *start))]
#[invariant(entered_by.is_none() == (*start == 0))]
struct NameSearchFrame {
    start: usize,
    cursor: usize,
    proposals: Rc<[RafsiLayout]>,
    entered_by: Option<NameLayoutId>,
}

#[requires(!search.session.phonemes().is_empty())]
#[ensures(true)]
fn find_qualified_name_plan<P: NamePiecePolicy, T>(
    search: &NamePlanSearch<'_, '_>,
    policy: &mut P,
    winner: impl FnOnce(&RafsiPlan<'_>, P::Final) -> T,
) -> Result<Option<T>, crate::MorphologyError> {
    let session = &search.session;
    let chars = session.phonemes();
    let mut marks = HashMap::<NameLayoutId, NameLayoutMark>::new();
    // `path[i]` entered `frames[i + 1]`, so `frames.len() == path.len() + 1`
    // between steps, and the last piece of `path` is the left piece of every
    // joint that the top frame tries.
    let mut path = Vec::<RafsiLayout>::new();
    count_recognition_work!(NameDecomposition, Evaluate);
    let mut frames = vec![new!(NameSearchFrame {
        start: 0,
        cursor: 0,
        proposals: search.proposals_at(0),
        entered_by: None,
    })];
    while let Some(frame) = frames.pop() {
        if session.cancellation.is_cancelled() {
            return Err(crate::MorphologyError::Interrupted);
        }
        debug_assert_eq!(frames.len(), path.len());
        let Some(proposal) = frame.proposals.get(frame.cursor).cloned() else {
            // Every continuation of this state failed. A later path that
            // reaches the same layout fails the same way.
            if let Some(id) = frame.entered_by {
                path.pop();
                marks.insert(id, NameLayoutMark::Dead);
            }
            continue;
        };
        let id = NameLayoutId {
            start: frame.start,
            index: frame.cursor,
        };
        let next_cursor = frame.cursor + 1;
        frames.push(frame.with_data(data! { cursor: next_cursor }));
        count_recognition_work!(NameDecomposition, VisitCandidate);
        #[cfg(test)]
        NAME_PROPOSAL_WORK.with(|work| work.set(work.get() + 1));
        let final_piece = proposal.hyphen_end == chars.len();
        let mark = if final_piece {
            None
        } else {
            marks.get(&id).copied()
        };
        if mark == Some(NameLayoutMark::Dead) {
            continue;
        }
        if mark.is_none() && !policy.admits(chars, &proposal) {
            if !final_piece {
                marks.insert(id, NameLayoutMark::Dead);
            }
            continue;
        }
        let Some(evidence) = name_piece_evidence(session, path.last(), &proposal, final_piece)?
        else {
            continue;
        };
        if !final_piece && mark.is_none() {
            // The decision reads the piece alone. Any joint that recognizes
            // the piece gives the same answer, so it is kept for the layout.
            let accepted = policy.accepts_nonfinal(chars, &proposal, &evidence)?;
            marks.insert(
                id,
                if accepted {
                    NameLayoutMark::Accepted
                } else {
                    NameLayoutMark::Dead
                },
            );
            if !accepted {
                continue;
            }
        }
        if final_piece {
            let Some(decision) = policy.accepts_final(chars, &proposal, &evidence)? else {
                continue;
            };
            path.push(proposal);
            count_recognition_work!(NameDecomposition, Emit, path.len() as u64);
            let plan = new!(RafsiPlan {
                phonemes: chars,
                pieces: path.as_slice(),
                domain: RafsiDomain::DirectName
            });
            return Ok(Some(winner(&plan, decision)));
        }
        count_recognition_work!(NameDecomposition, Follow);
        count_recognition_work!(NameDecomposition, Evaluate);
        let start = proposal.hyphen_end;
        path.push(proposal);
        frames.push(new!(NameSearchFrame {
            start,
            cursor: 0,
            proposals: search.proposals_at(start),
            entered_by: Some(id),
        }));
    }
    Ok(None)
}

/// The recognized right piece of one trial of a name search: alone at the
/// start of the name, or joined to `previous` with the reading convention.
/// `None` when the piece or the joint fails.
#[requires(previous.is_none_or(|previous| previous.hyphen_end == proposal.start))]
#[requires(previous.is_some() == (proposal.start != 0))]
#[ensures(true)]
fn name_piece_evidence<'a>(
    session: &RafsiRecognitionSession<'a, '_>,
    previous: Option<&RafsiLayout>,
    proposal: &RafsiLayout,
    final_piece: bool,
) -> Result<Option<RecognizedRafsi<'a>>, crate::MorphologyError> {
    let chars = session.phonemes();
    let right = new!(RafsiContext {
        phonemes: chars,
        start: proposal.start,
        body_end: proposal.body_end,
        hyphen_end: proposal.hyphen_end,
        usage: if final_piece {
            RafsiUse::NameFinal
        } else {
            RafsiUse::NameNonFinal
        },
    });
    let Some(previous) = previous else {
        return Ok(session.recognize(&right, proposal.kind)?.ok());
    };
    let left = new!(RafsiContext {
        phonemes: chars,
        start: previous.start,
        body_end: previous.body_end,
        hyphen_end: previous.hyphen_end,
        usage: RafsiUse::NameNonFinal
    });
    count_recognition_work!(NameDecomposition, Bond);
    let decision = session.join_rafsi_in_context(
        &left,
        previous.kind,
        &right,
        proposal.kind,
        NameHyphenConstraint::Generated,
        NameJointConvention::Reading,
    )?;
    let data!(JointDecision::Joined { evidence, .. }) = decision.into_data() else {
        return Ok(None);
    };
    Ok(Some(evidence.into_data().right))
}

#[requires(!text.is_empty())]
#[ensures(true)]
fn find_name_plan<T>(
    text: &str,
    spelling: &RafsiSpellingSession<'_>,
    mut accept: impl FnMut(&RafsiPlan<'_>, &RecognizedRafsi<'_>) -> Option<T>,
) -> Result<Option<T>, crate::MorphologyError> {
    let chars = text_chars(text);
    let session = spelling.for_plan(&chars);
    let search = NamePlanSearch::new(session);
    collect_name_plans(&search, 0, &mut Vec::new(), &mut accept)
}

#[invariant(proposals.borrow().len() == session.phonemes().len() && next_y.len() == session.phonemes().len())]
struct NamePlanSearch<'a, 'token> {
    session: RafsiRecognitionSession<'a, 'token>,
    proposals: std::cell::RefCell<Vec<Option<Rc<[RafsiLayout]>>>>,
    next_y: Vec<Option<usize>>,
}

impl<'a, 'token> NamePlanSearch<'a, 'token> {
    #[requires(true)]
    #[ensures(true)]
    fn new(session: RafsiRecognitionSession<'a, 'token>) -> Self {
        let chars = session.phonemes();
        let mut next_y = vec![None; chars.len()];
        let mut following_y = None;
        for (index, phoneme) in chars.iter().enumerate().rev() {
            if is_y(*phoneme) {
                following_y = Some(index);
            }
            next_y[index] = following_y;
        }
        new!(NamePlanSearch {
            session,
            proposals: std::cell::RefCell::new(vec![None; chars.len()]),
            next_y,
        })
    }

    #[requires(start < self.session.phonemes().len())]
    #[ensures(true)]
    fn proposals_at(&self, start: usize) -> Rc<[RafsiLayout]> {
        let mut proposals = self.proposals.borrow_mut();
        let result = proposals[start].get_or_insert_with(|| {
            name_proposals(self.session.nuclei(), start, self.next_y[start])
        });
        Rc::clone(result)
    }
}

#[requires(start < nuclei.chars.len())]
#[ensures(ret.iter().all(|piece| piece.start == start && piece.hyphen_end <= nuclei.chars.len()))]
fn name_proposals(
    nuclei: NucleusLookahead<'_>,
    start: usize,
    next_y: Option<usize>,
) -> Rc<[RafsiLayout]> {
    #[cfg(test)]
    NAME_PROPOSAL_WORK.with(|work| work.set(work.get() + 1));
    let chars = nuclei.chars;
    let mut proposals = Vec::new();
    if start != 0 {
        let kind = if cvc_rafsi_end(nuclei, start) == Some(chars.len()) {
            RafsiFormKind::Cvc
        } else if long_rafsi_ends(nuclei, start).contains(&chars.len()) {
            RafsiFormKind::Long
        } else {
            RafsiFormKind::NameFuhivlaStem
        };
        proposals.push(new!(RafsiLayout {
            start,
            body_end: chars.len(),
            hyphen_end: chars.len(),
            kind,
            constraint: NameHyphenConstraint::Generated,
        }));
    }
    let mut ordinary = Vec::new();
    let mut append = |body_end, kind| {
        ordinary.push(new!(RafsiLayout {
            start,
            body_end,
            hyphen_end: body_end,
            kind,
            constraint: NameHyphenConstraint::Generated
        }))
    };
    if let Some(end) = cvc_rafsi_end(nuclei, start) {
        append(end, RafsiFormKind::Cvc);
    }
    if let Some(end) = ccv_rafsi_end(nuclei, start) {
        append(end, RafsiFormKind::Ccv);
    }
    for end in cvv_rafsi_base_ends(nuclei, start) {
        append(
            end,
            if end == start + 3 {
                RafsiFormKind::DiphthongCvv
            } else {
                RafsiFormKind::ApostropheCvv
            },
        );
    }
    for end in long_rafsi_ends(nuclei, start) {
        append(end, RafsiFormKind::Long);
    }
    for body in ordinary {
        let body_end = body.body_end;
        let kind = body.kind;
        if body_end >= chars.len() {
            continue;
        }
        proposals.push(new!(RafsiLayout {
            start,
            body_end,
            hyphen_end: body_end,
            kind,
            constraint: NameHyphenConstraint::Generated
        }));
        if let Some(hyphen) = recognize_indexed_bonding_hyphen_at(nuclei, body_end) {
            let hyphen_end = body_end + hyphen.as_str().len();
            if hyphen_end < chars.len() {
                proposals.push(new!(RafsiLayout {
                    start,
                    body_end,
                    hyphen_end,
                    kind,
                    constraint: NameHyphenConstraint::Generated
                }));
            }
        }
    }
    // The BPFK head and stress rules consume normal syllables (which
    // exclude y) and consonantal syllables. Neither extended role can
    // cross the first y. The real suffix still goes to the recognizer.
    if let Some(y_index) = next_y {
        let (body_end, kind) = if y_index > start && chars[y_index - 1] == '\'' {
            (y_index - 1, ExtendedRafsiKind::BrivlaHead)
        } else {
            (y_index, ExtendedRafsiKind::FuhivlaOnset)
        };
        if body_end > start
            && let Some(hyphen) = recognize_indexed_bonding_hyphen_at(nuclei, body_end)
        {
            let hyphen_end = body_end + hyphen.as_str().len();
            if hyphen_end < chars.len()
                && kept_extended_role_permitted(&chars[start..body_end], kind)
            {
                proposals.push(new!(RafsiLayout {
                    start,
                    body_end,
                    hyphen_end,
                    kind: RafsiFormKind::Extended { kind },
                    constraint: NameHyphenConstraint::Generated
                }));
            }
        }
    }
    proposals.into()
}

/// Whether a kept body may take an extended role, as
/// `permits_candidate_roles` decides for one kept extended role.
///
/// Many starts can share the first `y` after them, so a copy of each body
/// would cost the square of the name length. Only an ordinary short rafsi
/// shape refuses a kept extended role: a long rafsi or a gismu shape passes
/// (see `permits_candidate_roles`). `ShortRafsiShape::matches_form` accepts
/// exactly three or four letters, so a longer body passes without a copy.
#[requires(!body.is_empty())]
#[ensures(body.len() > 4 -> ret)]
#[bityzba::expensive_ensures(ret == super::candidate::permits_candidate_roles(
    &body.iter().collect::<String>(),
    &[RafsiFormKind::Extended { kind }],
    RafsiOrigin::Kept,
))]
fn kept_extended_role_permitted(body: &[char], kind: ExtendedRafsiKind) -> bool {
    if body.len() > 4 {
        return true;
    }
    #[cfg(test)]
    NAME_ROLE_LETTERS.with(|letters| letters.set(letters.get() + body.len()));
    super::candidate::permits_candidate_roles(
        &body.iter().collect::<String>(),
        &[RafsiFormKind::Extended { kind }],
        RafsiOrigin::Kept,
    )
}

#[invariant(true)]
struct NamePathGuard<'path> {
    pieces: &'path mut Vec<RafsiLayout>,
}

impl<'path> NamePathGuard<'path> {
    #[requires(true)]
    #[ensures(ret.pieces.last() == Some(layout))]
    fn push(pieces: &'path mut Vec<RafsiLayout>, layout: &RafsiLayout) -> Self {
        pieces.push(layout.clone());
        Self { pieces }
    }
}

impl Drop for NamePathGuard<'_> {
    #[requires(!self.pieces.is_empty())]
    #[ensures(self.pieces.len() + 1 == old(self.pieces.len()))]
    fn drop(&mut self) {
        self.pieces.pop();
    }
}

#[requires(start < search.session.phonemes().len())]
#[requires(pieces.last().is_none_or(|piece| piece.hyphen_end == start))]
#[ensures(true)]
fn collect_name_plans<'a, T>(
    search: &NamePlanSearch<'a, '_>,
    start: usize,
    pieces: &mut Vec<RafsiLayout>,
    accept: &mut impl FnMut(&RafsiPlan<'_>, &RecognizedRafsi<'_>) -> Option<T>,
) -> Result<Option<T>, crate::MorphologyError> {
    let session = &search.session;
    if session.cancellation.is_cancelled() {
        return Err(crate::MorphologyError::Interrupted);
    }
    let chars = session.phonemes();
    count_recognition_work!(NameDecomposition, Evaluate);
    let at_start = search.proposals_at(start);
    for proposal in &*at_start {
        count_recognition_work!(NameDecomposition, VisitCandidate);
        #[cfg(test)]
        NAME_PROPOSAL_WORK.with(|work| work.set(work.get() + 1));
        let final_piece = proposal.hyphen_end == chars.len();
        let right = new!(RafsiContext {
            phonemes: chars,
            start,
            body_end: proposal.body_end,
            hyphen_end: proposal.hyphen_end,
            usage: if final_piece {
                RafsiUse::NameFinal
            } else {
                RafsiUse::NameNonFinal
            },
        });
        let right_evidence = if let Some(previous) = pieces.last() {
            let left = new!(RafsiContext {
                phonemes: chars,
                start: previous.start,
                body_end: previous.body_end,
                hyphen_end: previous.hyphen_end,
                usage: RafsiUse::NameNonFinal
            });
            count_recognition_work!(NameDecomposition, Bond);
            let decision = session.join_rafsi_in_context(
                &left,
                previous.kind,
                &right,
                proposal.kind,
                NameHyphenConstraint::Generated,
                NameJointConvention::Reading,
            )?;
            let data!(JointDecision::Joined { evidence, .. }) = decision.into_data() else {
                continue;
            };
            evidence.into_data().right
        } else {
            let Ok(evidence) = session.recognize(&right, proposal.kind)? else {
                continue;
            };
            evidence
        };
        let next = proposal.hyphen_end;
        let path = NamePathGuard::push(pieces, proposal);
        let result = if final_piece {
            count_recognition_work!(NameDecomposition, Emit, path.pieces.len() as u64);
            let plan = new!(RafsiPlan {
                phonemes: chars,
                pieces: path.pieces.as_slice(),
                domain: RafsiDomain::DirectName
            });
            accept(&plan, &right_evidence)
        } else {
            count_recognition_work!(NameDecomposition, Follow);
            collect_name_plans(search, next, path.pieces, accept)?
        };
        if result.is_some() {
            return Ok(result);
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::segment::recognition_cache::CACHE_CONSTRUCTIONS;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn name_reader_work_scales_with_the_number_of_pieces() {
        for stem in ["ku'arky", "lefmy"] {
            let mut previous = None;
            for count in [12, 24, 48, 96] {
                let word = stem.repeat(count) + "klam";
                let token = CancellationToken::never();
                NAME_PROPOSAL_WORK.set(0);
                session::RAFSI_RECOGNITION_WORK.set(0);
                let before = CACHE_CONSTRUCTIONS.get();
                let result = find_name_rafsi_plan(&word, &token, |plan, _| {
                    (plan.pieces.len() == count + 1).then_some(())
                })
                .unwrap();
                assert_eq!(result, Some(()), "{stem} x {count}");
                let proposals = NAME_PROPOSAL_WORK.get();
                let recognitions = session::RAFSI_RECOGNITION_WORK.get();
                let caches = CACHE_CONSTRUCTIONS.get() - before;
                eprintln!(
                    "{stem} x {count}: {proposals} proposals, {recognitions} recognitions, {caches} morphology caches"
                );
                assert_eq!(caches, 1, "{stem} x {count} needs one morphology cache");
                assert!(proposals >= count && recognitions >= count);
                if let Some((last_proposals, last_recognitions)) = previous {
                    // The chain doubles. Allow a fixed cost for the different
                    // first and last positions in each spelling.
                    assert!(proposals <= 2 * last_proposals + 8, "{proposals}");
                    assert!(recognitions <= 2 * last_recognitions + 8, "{recognitions}");
                }
                previous = Some((proposals, recognitions));
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn extended_role_test_copies_only_short_bodies() {
        for count in [8, 16, 32, 64] {
            let word = "sel".repeat(count) + "yspageti'yklam";
            NAME_ROLE_LETTERS.set(0);
            let _ = find_name_rafsi_plan(&word, &CancellationToken::never(), |_, _| None::<()>)
                .unwrap();
            let letters = NAME_ROLE_LETTERS.get();
            // Each start copies at most one body of at most four letters.
            assert!(letters <= 4 * word.len(), "{count}: {letters}");
        }
        for (body, kind) in [
            ("sel", ExtendedRafsiKind::FuhivlaOnset),
            ("co'a", ExtendedRafsiKind::BrivlaHead),
            ("co'a", ExtendedRafsiKind::FuhivlaOnset),
            ("klam", ExtendedRafsiKind::FuhivlaOnset),
            ("klama", ExtendedRafsiKind::BrivlaHead),
            ("spageti", ExtendedRafsiKind::BrivlaHead),
        ] {
            let chars = body.chars().collect::<Vec<_>>();
            assert_eq!(
                kept_extended_role_permitted(&chars, kind),
                super::super::candidate::permits_candidate_roles(
                    body,
                    &[RafsiFormKind::Extended { kind }],
                    RafsiOrigin::Kept,
                ),
                "{body}"
            );
        }
    }

    /// A policy that refuses each piece whose body is in `refused`.
    #[invariant(true)]
    struct RefuseBodies<'a> {
        refused: &'a [&'a str],
    }

    impl RefuseBodies<'_> {
        #[requires(layout.body_end <= phonemes.len())]
        #[ensures(true)]
        fn accepts(&self, phonemes: &[char], layout: &RafsiLayout) -> bool {
            let body = phonemes[layout.start..layout.body_end]
                .iter()
                .collect::<String>();
            !self.refused.contains(&body.as_str())
        }
    }

    #[contract_trait]
    impl NamePiecePolicy for RefuseBodies<'_> {
        type Final = usize;

        fn admits(&mut self, _phonemes: &[char], _layout: &RafsiLayout) -> bool {
            true
        }

        fn accepts_nonfinal(
            &mut self,
            phonemes: &[char],
            layout: &RafsiLayout,
            _piece: &RecognizedRafsi<'_>,
        ) -> Result<bool, crate::MorphologyError> {
            Ok(self.accepts(phonemes, layout))
        }

        fn accepts_final(
            &mut self,
            phonemes: &[char],
            layout: &RafsiLayout,
            _piece: &RecognizedRafsi<'_>,
        ) -> Result<Option<usize>, crate::MorphologyError> {
            Ok(self.accepts(phonemes, layout).then_some(layout.start))
        }
    }

    /// The qualified search gives the first plan of the callback search
    /// whose pieces all pass.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn qualified_search_gives_the_first_plan_whose_pieces_pass() {
        let token = CancellationToken::never();
        for (word, refused) in [
            ("ku'arkyku'arkyklam", &[][..]),
            ("ku'arkyku'arkyklam", &["klam"][..]),
            ("ku'arkyku'arkyklam", &["ku'arkyklam"][..]),
            ("selyspageti'yklam", &["spageti"][..]),
            ("bacybacyklam", &[][..]),
            ("selsely'enr", &["sel"][..]),
            ("co'a'y'enr", &[][..]),
            ("selyklama'ybajr", &["klama"][..]),
        ] {
            let session = RafsiSpellingSession::new(&token);
            let mut policy = RefuseBodies { refused };
            let actual = session
                .find_qualified_name_plan(word, &mut policy, |plan, start| {
                    (plan.pieces.to_vec(), start)
                })
                .unwrap();
            let expected = find_name_rafsi_plan(word, &token, |plan, _| {
                plan.pieces
                    .iter()
                    .all(|piece| policy.accepts(plan.phonemes, piece))
                    .then(|| {
                        let pieces = plan.pieces.to_vec();
                        let start = pieces.last().unwrap().start;
                        (pieces, start)
                    })
            })
            .unwrap();
            assert_eq!(actual, expected, "{word} without {refused:?}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn name_reader_retains_extended_roles_and_final_stem_boundaries() {
        for (left, kind, ending) in [
            ("sel", RafsiFormKind::Cvc, "y"),
            ("klam", RafsiFormKind::Long, "y"),
            ("bajr", RafsiFormKind::Long, "y"),
            ("lefm", RafsiFormKind::Long, "y"),
            (
                "spageti",
                RafsiFormKind::Extended {
                    kind: ExtendedRafsiKind::BrivlaHead,
                },
                "'y",
            ),
            (
                "ku'ark",
                RafsiFormKind::Extended {
                    kind: ExtendedRafsiKind::FuhivlaOnset,
                },
                "y",
            ),
            (
                "abniien",
                RafsiFormKind::Extended {
                    kind: ExtendedRafsiKind::FuhivlaOnset,
                },
                "y",
            ),
            (
                "ierx",
                RafsiFormKind::Extended {
                    kind: ExtendedRafsiKind::FuhivlaOnset,
                },
                "y",
            ),
        ] {
            for (right, link) in [("enr", "'"), ("ierx", ""), ("ku'ark", ""), ("abniien", "'")] {
                let spelling = format!("{left}{ending}{link}{right}");
                let plans = parse_name_rafsi_plans(&spelling, &CancellationToken::never()).unwrap();
                assert!(
                    plans.iter().any(|plan| plan.pieces.len() == 2
                        && plan.pieces[0].kind == kind
                        && plan.pieces[0].body_end == left.len()
                        && plan.pieces[0].hyphen_end == left.len() + ending.len() + link.len()
                        && plan.pieces[1].kind == RafsiFormKind::NameFuhivlaStem),
                    "{spelling}: {plans:?}"
                );
            }
        }
        for word in [
            "selyklama'ybajr",
            "selyjbobau'ybajr",
            "spageti'yklam",
            "baurok",
        ] {
            assert!(
                !parse_name_rafsi_plans(word, &CancellationToken::never())
                    .unwrap()
                    .is_empty(),
                "{word}"
            );
        }
        let plans = parse_name_rafsi_plans("co'a'y'enr", &CancellationToken::never()).unwrap();
        assert!(plans.iter().any(|plan| plan.pieces.len() == 2
            && plan.pieces[0].kind
                == RafsiFormKind::Extended {
                    kind: ExtendedRafsiKind::BrivlaHead,
                }
            && plan.pieces[0].body_end == 4
            && plan.pieces[0].hyphen_end == 7
            && plan.pieces[1].kind == RafsiFormKind::NameFuhivlaStem));
        for word in ["selybaj", "klamrakt", "spagetirakt", "sely'ierx", "selyenr"] {
            assert!(
                parse_name_rafsi_plans(word, &CancellationToken::never())
                    .unwrap()
                    .is_empty(),
                "{word}"
            );
        }
    }
}
