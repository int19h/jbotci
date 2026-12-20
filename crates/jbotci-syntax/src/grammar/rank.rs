#[allow(unused_imports)]
use bityzba::{data, ensures, invariant, new, requires};

use super::*;

// Each borrowed form is already a valid rule path. The shape is the contract,
// so the variants need no extra invariant.
#[invariant(::Path(_) => true)]
#[invariant(::Chain(_) => true)]
#[derive(Clone, Copy)]
pub(super) enum RankLabelPath<'a> {
    Path(&'a RulePath),
    Chain(&'a SharedStack<SyntaxRuleFrame>),
}

impl<'a> RankLabelPath<'a> {
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn path(path: &'a RulePath) -> Self {
        Self::Path(path)
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn chain(chain: &'a SharedStack<SyntaxRuleFrame>) -> Self {
        Self::Chain(chain)
    }

    #[requires(true)]
    #[ensures(true)]
    fn len(&self) -> usize {
        match self {
            Self::Path(path) => path.len(),
            Self::Chain(chain) => chain.len(),
        }
    }
}

#[invariant(*reach <= path.len())]
pub(super) struct RankLabel<'a> {
    pub(super) path: RankLabelPath<'a>,
    pub(super) rank: usize,
    pub(super) order: usize,
    pub(super) reach: usize,
}

impl<'a> RankLabel<'a> {
    #[requires(reach <= path.len())]
    #[ensures(ret.reach == reach)]
    pub(super) fn new(path: RankLabelPath<'a>, rank: usize, order: usize, reach: usize) -> Self {
        new!(RankLabel {
            path,
            rank,
            order,
            reach,
        })
    }
}

#[invariant(*floor < node.height() && node.height() <= *key)]
struct ChainLabel<'a> {
    node: &'a Rc<SharedStackNode<SyntaxRuleFrame>>,
    key: usize,
    order: usize,
    floor: usize,
}

impl<'a> ChainLabel<'a> {
    #[requires(floor < node.height() && node.height() <= key)]
    #[ensures(ret.floor == floor && ret.key == key)]
    fn new(
        node: &'a Rc<SharedStackNode<SyntaxRuleFrame>>,
        key: usize,
        order: usize,
        floor: usize,
    ) -> Self {
        new!(ChainLabel {
            node,
            key,
            order,
            floor,
        })
    }
}

#[invariant(::Observations { .. } => true)]
#[invariant(::Nested { .. } => true)]
#[invariant(::Restricted { .. } => true)]
enum RankCollectionFrame<'a, 'tokens> {
    Observations {
        observations: &'a [SyntaxDiagnosticObservation<'tokens>],
        base: usize,
        next: usize,
        min_inner: Option<SyntaxFrameRank>,
    },
    Nested {
        key: *const SyntaxDiagnosticObservations<'tokens>,
        nested: &'a SyntaxDiagnosticReplay<'tokens>,
        base: usize,
    },
    Restricted {
        restored_at: &'a SharedStack<SyntaxRuleFrame>,
        base: usize,
    },
}

#[invariant(true)]
struct RankLabelCollector<'a, 'tokens> {
    position: TokenLocation,
    labels: Vec<RankLabel<'a>>,
    next_order: usize,
    min_inner: HashMap<*const SyntaxDiagnosticObservations<'tokens>, Option<SyntaxFrameRank>>,
}

#[requires(true)]
#[ensures(true)]
fn minimum_rank(
    current: Option<SyntaxFrameRank>,
    found: SyntaxFrameRank,
) -> Option<SyntaxFrameRank> {
    Some(current.map_or(found, |current| current.min(found)))
}

impl<'a, 'tokens> RankLabelCollector<'a, 'tokens> {
    #[requires(true)]
    #[ensures(ret.labels.is_empty() && ret.next_order == 0)]
    fn new(position: TokenLocation) -> Self {
        Self {
            position,
            labels: Vec::new(),
            next_order: 0,
            min_inner: HashMap::new(),
        }
    }

    #[requires(true)]
    #[ensures(ret == old(self.next_order) && self.next_order == ret + 1)]
    fn discover(&mut self) -> usize {
        let order = self.next_order;
        self.next_order += 1;
        order
    }

    #[requires(true)]
    #[ensures(ret.is_some())]
    fn offer_nested(
        &mut self,
        nested: &'a SyntaxDiagnosticReplay<'tokens>,
        base: usize,
        inner: SyntaxFrameRank,
    ) -> Option<SyntaxFrameRank> {
        let reach = nested.invoked_at.len().saturating_sub(base);
        self.labels.push(RankLabel::new(
            RankLabelPath::path(&nested.invoked_at),
            inner.rank,
            inner.order,
            reach,
        ));
        #[cfg(any(test, feature = "parser_work_counters"))]
        note_recovery_rank_label();
        Some(SyntaxFrameRank {
            rank: inner.rank + reach,
            order: inner.order,
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn collect(&mut self, observations: &'a [SyntaxDiagnosticObservation<'tokens>]) {
        let mut frames = vec![RankCollectionFrame::Observations {
            observations,
            base: 0,
            next: 0,
            min_inner: None,
        }];
        let mut returned = None::<Option<SyntaxFrameRank>>;
        while !frames.is_empty() {
            match frames.last_mut().expect("a collection frame is active") {
                RankCollectionFrame::Observations {
                    observations,
                    base,
                    next,
                    min_inner,
                } => {
                    if let Some(inner) = returned.take() {
                        if let Some(inner) = inner {
                            *min_inner = minimum_rank(*min_inner, inner);
                        }
                    }
                    let Some(observation) = observations.get(*next) else {
                        let result = *min_inner;
                        frames.pop();
                        returned = Some(result);
                        continue;
                    };
                    *next += 1;
                    let base = *base;
                    match observation.as_data() {
                        data!(SyntaxDiagnosticObservation::Candidate(error)) => {
                            if error.failure_location() != self.position {
                                continue;
                            }
                            let reach = error.active_rule_frame_count().saturating_sub(base);
                            let order = self.discover();
                            self.labels.push(RankLabel::new(
                                RankLabelPath::path(error.active_rule_stack()),
                                0,
                                order,
                                reach,
                            ));
                            #[cfg(any(test, feature = "parser_work_counters"))]
                            note_recovery_rank_label();
                            *min_inner =
                                minimum_rank(*min_inner, SyntaxFrameRank { rank: reach, order });
                        }
                        data!(SyntaxDiagnosticObservation::Nested(nested)) => {
                            if nested_furthest_candidate_start(&nested.observations)
                                .is_none_or(|furthest| furthest < self.position)
                            {
                                continue;
                            }
                            let key = Rc::as_ptr(&nested.observations);
                            if let Some(cached) = self.min_inner.get(&key).copied() {
                                let inner = cached.map(|inner| SyntaxFrameRank {
                                    rank: inner.rank,
                                    order: self.discover(),
                                });
                                if let Some(inner) = inner {
                                    let found = self.offer_nested(nested, base, inner);
                                    *min_inner = minimum_rank(*min_inner, found.unwrap());
                                }
                                continue;
                            }
                            frames.push(RankCollectionFrame::Nested { key, nested, base });
                            frames.push(RankCollectionFrame::Observations {
                                observations: &nested.observations.observations,
                                base: nested.observations.caller_rule_len,
                                next: 0,
                                min_inner: None,
                            });
                        }
                        data!(SyntaxDiagnosticObservation::Restricted {
                            start,
                            observations: restricted,
                            restored_at,
                        }) => {
                            if *start != self.position {
                                continue;
                            }
                            frames.push(RankCollectionFrame::Restricted { restored_at, base });
                            frames.push(RankCollectionFrame::Observations {
                                observations: restricted,
                                base,
                                next: 0,
                                min_inner: None,
                            });
                        }
                        data!(SyntaxDiagnosticObservation::Preserved(_)) => {}
                    }
                }
                RankCollectionFrame::Nested { key, nested, base } => {
                    let inner = returned.take().expect("the nested evaluation returned");
                    self.min_inner.insert(*key, inner);
                    let found = inner.and_then(|inner| self.offer_nested(nested, *base, inner));
                    frames.pop();
                    returned = Some(found);
                }
                RankCollectionFrame::Restricted { restored_at, base } => {
                    let inner = returned.take().expect("the restricted evaluation returned");
                    let found = inner.map(|inner| {
                        let mut found = inner;
                        let reach = restored_at.len().saturating_sub(*base);
                        let order = self.discover();
                        self.labels.push(RankLabel::new(
                            RankLabelPath::chain(restored_at),
                            0,
                            order,
                            reach,
                        ));
                        #[cfg(any(test, feature = "parser_work_counters"))]
                        note_recovery_rank_label();
                        found = found.min(SyntaxFrameRank { rank: reach, order });
                        found
                    });
                    frames.pop();
                    returned = Some(found);
                }
            }
        }
    }
}

#[invariant(true)]
struct RankChainPainter<'a> {
    jump: HashMap<
        *const SharedStackNode<SyntaxRuleFrame>,
        Option<&'a Rc<SharedStackNode<SyntaxRuleFrame>>>,
    >,
    ranks: HashMap<SyntaxRuleFrame, SyntaxFrameRank>,
}

impl<'a> RankChainPainter<'a> {
    #[requires(true)]
    #[ensures(true)]
    fn new() -> Self {
        Self {
            jump: HashMap::new(),
            ranks: HashMap::new(),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn find(
        &mut self,
        mut node: Option<&'a Rc<SharedStackNode<SyntaxRuleFrame>>>,
    ) -> Option<&'a Rc<SharedStackNode<SyntaxRuleFrame>>> {
        let mut trail = Vec::new();
        while let Some(current) = node {
            let Some(parent) = self.jump.get(&Rc::as_ptr(current)).copied() else {
                break;
            };
            trail.push(Rc::as_ptr(current));
            node = parent;
            #[cfg(any(test, feature = "parser_work_counters"))]
            note_recovery_rank_jump_step();
        }
        for key in trail {
            self.jump.insert(key, node);
        }
        node
    }

    #[requires(true)]
    #[ensures(true)]
    fn offer(&mut self, frame: &SyntaxRuleFrame, rank: SyntaxFrameRank) {
        self.ranks
            .entry(frame.clone())
            .and_modify(|kept| *kept = (*kept).min(rank))
            .or_insert(rank);
    }

    #[expensive_requires(labels.windows(2).all(|pair| (pair[0].key, pair[0].order) <= (pair[1].key, pair[1].order)))]
    #[ensures(true)]
    fn paint(&mut self, labels: &[ChainLabel<'a>]) {
        for label in labels {
            let mut node = self.find(Some(label.node));
            while let Some(current) = node {
                if current.height() <= label.floor {
                    break;
                }
                self.offer(
                    current.value(),
                    SyntaxFrameRank {
                        rank: label.key - current.height(),
                        order: label.order,
                    },
                );
                #[cfg(any(test, feature = "parser_work_counters"))]
                note_recovery_rank_node_painted();
                let parent = current.parent();
                self.jump.insert(Rc::as_ptr(current), parent);
                node = self.find(parent);
            }
        }
    }
}

#[requires(true)]
#[expensive_ensures(ret.iter().all(|label| label.floor < label.node.height() && label.node.height() <= label.key))]
fn expand_labels<'a>(labels: &mut [RankLabel<'a>]) -> Vec<ChainLabel<'a>> {
    labels.sort_by_key(|label| (label.rank, label.order));
    let mut expanded = HashMap::<*const MovedRulePath, usize>::new();
    let mut chains = Vec::new();
    for label in labels {
        let mut current = (label.path, label.rank, label.order, label.reach);
        loop {
            #[cfg(any(test, feature = "parser_work_counters"))]
            note_recovery_rank_path_step();
            let (path, rank, order, reach) = current;
            if reach == 0 {
                break;
            }
            let chain = match path {
                RankLabelPath::Chain(chain) => Some(chain),
                RankLabelPath::Path(path) => match path.as_data() {
                    data!(RulePath::Chain(chain)) => Some(chain),
                    data!(RulePath::Moved(moved)) => {
                        let known = expanded.entry(Rc::as_ptr(moved)).or_default();
                        if *known >= reach {
                            break;
                        }
                        *known = reach;
                        if reach < moved.inner_frames {
                            #[cfg(any(test, feature = "parser_work_counters"))]
                            note_recovery_rank_short_label();
                        }
                        if reach > moved.inner_frames {
                            let caller_reach = reach - moved.inner_frames;
                            chains.push(ChainLabel::new(
                                moved
                                    .caller
                                    .head()
                                    .expect("a positive caller reach has a chain head"),
                                rank + moved.inner_frames + moved.caller.len(),
                                order,
                                moved.caller.len() - caller_reach,
                            ));
                        }
                        current = (
                            RankLabelPath::path(&moved.inner),
                            rank,
                            order,
                            reach.min(moved.inner_frames),
                        );
                        continue;
                    }
                },
            };
            if let Some(chain) = chain {
                chains.push(ChainLabel::new(
                    chain.head().expect("a positive chain reach has a head"),
                    rank + chain.len(),
                    order,
                    chain.len() - reach,
                ));
            }
            break;
        }
    }
    chains
}

#[requires(true)]
#[ensures(true)]
fn sorted_ranks(ranks: HashMap<SyntaxRuleFrame, SyntaxFrameRank>) -> Vec<RecoveryFrameRank> {
    let mut ranks = ranks
        .into_iter()
        .map(|(frame, rank)| RecoveryFrameRank { frame, rank })
        .collect::<Vec<_>>();
    ranks.sort_by(|left, right| {
        (
            left.frame.instance.start,
            left.frame.instance.rule,
            left.rank,
        )
            .cmp(&(
                right.frame.instance.start,
                right.frame.instance.rule,
                right.rank,
            ))
    });
    ranks
}

#[requires(true)]
#[ensures(true)]
pub(super) fn paint_recovery_rank_labels(mut labels: Vec<RankLabel<'_>>) -> Vec<RecoveryFrameRank> {
    let mut chains = expand_labels(&mut labels);
    chains.sort_by_key(|label| (label.key, label.order));
    let mut painter = RankChainPainter::new();
    painter.paint(&chains);
    sorted_ranks(painter.ranks)
}

#[requires(true)]
#[ensures(true)]
pub(super) fn recovery_frame_ranks_at(
    observations: &[SyntaxDiagnosticObservation<'_>],
    position: TokenLocation,
) -> Vec<RecoveryFrameRank> {
    let mut collector = RankLabelCollector::new(position);
    collector.collect(observations);
    paint_recovery_rank_labels(collector.labels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[requires(start < 100_000)]
    #[ensures(true)]
    fn frame(start: usize) -> SyntaxRuleFrame {
        SyntaxRuleFrame::new(
            RuleInstance::new("frame", TokenLocation::at_index(start, 100_000)),
            false,
        )
    }

    #[requires(true)]
    #[ensures(true)]
    fn chain(len: usize, next: &mut usize) -> SharedStack<SyntaxRuleFrame> {
        let mut chain = SharedStack::empty();
        for _ in 0..len {
            chain = chain.pushed(frame(*next));
            *next += 1;
        }
        chain
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn painted_labels_match_brute_force_on_shared_short_paths() {
        let mut seed = 0xd1b5_4a32_u64;
        let mut random = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for case in 0..80 {
            let mut next = case * 1_000;
            let mut paths = Vec::new();
            for _ in 0..6 {
                let mut path = new!(RulePath::Chain(chain(random() as usize % 5, &mut next)));
                for _ in 0..4 {
                    let caller_len = random() as usize % (path.len() + 2);
                    let caller = chain(random() as usize % 4, &mut next);
                    path = path.moved(caller_len, &caller);
                }
                paths.push(path);
            }
            let mut labels = Vec::new();
            let mut brute = HashMap::<SyntaxRuleFrame, SyntaxFrameRank>::new();
            for order in 0..24 {
                let path = &paths[random() as usize % paths.len()];
                let reach = match order % 4 {
                    0 => 0,
                    1 => path.len(),
                    _ => random() as usize % (path.len() + 1),
                };
                let rank = random() as usize % 5;
                labels.push(RankLabel::new(
                    RankLabelPath::path(path),
                    rank,
                    order,
                    reach,
                ));
                for (distance, frame) in path.inner_to_outer().take(reach).enumerate() {
                    let offered = SyntaxFrameRank {
                        rank: rank + distance,
                        order,
                    };
                    brute
                        .entry(frame.clone())
                        .and_modify(|kept| *kept = (*kept).min(offered))
                        .or_insert(offered);
                }
            }
            assert_eq!(
                paint_recovery_rank_labels(labels),
                sorted_ranks(brute),
                "case {case}"
            );
        }
    }
}
