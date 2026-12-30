// Page find: the in-page search box of every route.
//
// Each route builds one `PageFindView` of its searchable content. The view
// is the only source of searchable text: the same frozen tree gives the
// find index its leaves and draws those leaves on the page. A leaf gets its
// `PageFindLeafId` when the view is frozen, before Dioxus sees it, so a
// skipped or repainted component cannot shift the marks of its neighbours.

#[invariant(true)]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct PageFindState {
    cukta: PageFindRouteState,
    vlacku: PageFindRouteState,
    gimfihi: PageFindRouteState,
    gentufa: PageFindRouteState,
    settings: PageFindRouteState,
}

impl PageFindState {
    #[requires(true)]
    #[ensures(true)]
    fn route_state(&self, route: AppRoute) -> &PageFindRouteState {
        match route {
            AppRoute::Cukta => &self.cukta,
            AppRoute::Vlacku => &self.vlacku,
            AppRoute::Gimfihi => &self.gimfihi,
            AppRoute::Gentufa => &self.gentufa,
            AppRoute::Settings => &self.settings,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn route_state_mut(&mut self, route: AppRoute) -> &mut PageFindRouteState {
        match route {
            AppRoute::Cukta => &mut self.cukta,
            AppRoute::Vlacku => &mut self.vlacku,
            AppRoute::Gimfihi => &mut self.gimfihi,
            AppRoute::Gentufa => &mut self.gentufa,
            AppRoute::Settings => &mut self.settings,
        }
    }
}

#[requires(true)]
#[ensures(update == PageFindRouteQueryUpdate::Clear -> state.route_state(route).query.is_empty() && state.route_state(route).active.is_none())]
#[expensive_ensures(state.route_state(route).query != old(state.route_state(route).query.clone()) -> state.route_state(route).active.is_none())]
#[ensures(state.route_state(route).result_content == old(state.route_state(route).result_content.clone()))]
fn set_page_find_query(
    state: &mut PageFindState,
    route: AppRoute,
    query: String,
    update: PageFindRouteQueryUpdate,
) {
    let route_state = state.route_state_mut(route);
    match update {
        // Neither update changes `result_content`. It names the content of
        // the view, and the view does not change with the query, so only the
        // sync effect writes it. The effect runs again only when the route,
        // the content or the count changes. A clear and a new query before
        // the next render leave all three as they were, so a value that the
        // clear erased would never come back, and no later step would run.
        PageFindRouteQueryUpdate::Replace => {
            if route_state.query != query {
                *route_state = route_state.clone().with_data(data! {
                    query: query,
                    active: None,
                });
            }
        }
        PageFindRouteQueryUpdate::Clear => {
            if !route_state.query.is_empty() || route_state.active.is_some() {
                *route_state = route_state.clone().with_data(data! {
                    query: String::new(),
                    active: None,
                });
            }
        }
    }
}

/// Step the active result of `route` in `drawn`, the presentation that the
/// control drew. Enter and both buttons come here. `current_view` is a direct
/// read of the view memo of the page.
///
/// An event can arrive before the page draws a new query, new results or a
/// new view, and then the result set of `drawn` no longer belongs to the
/// route. A step with its count could set an active result on an empty
/// query, or one past the end of the new results. A stale step therefore
/// changes nothing. The return value tells whether the step ran.
///
/// The route state does not show a new view: the sync effect records its
/// content only after the page draws it. So the step compares the drawn view
/// with `current_view`. A new view with the same content keeps the result
/// set, so the step still runs on it. Only then does the step project the
/// content of `current_view`.
#[requires(true)]
#[ensures(ret -> drawn.paint().index.as_ref().is_some_and(|index| state.route_state(route).active.as_ref().is_some_and(|active| active.index < index.matches.len())))]
#[expensive_ensures(ret -> drawn.paint().index.as_ref().is_some_and(|index| index.content == page_find_view_content(current_view)))]
#[expensive_ensures(!ret -> *state == old(state.clone()))]
fn step_page_find(
    state: &mut PageFindState,
    route: AppRoute,
    direction: PageFindDirection,
    drawn: &PageFindPresentation,
    current_view: &PageFindView,
) -> bool {
    let Some(index) = drawn.paint().index.as_deref() else {
        return false;
    };
    let route_state = state.route_state(route);
    if index.matches.is_empty()
        || route_state.query != index.query
        || route_state.result_content.as_ref() != Some(&index.content)
    {
        return false;
    }
    if drawn.view() != current_view && page_find_view_content(current_view) != index.content {
        return false;
    }
    update_page_find_active(state, route, direction, &index.matches);
    true
}

#[requires(!matches.is_empty())]
#[ensures(state.route_state(route).active.is_some())]
fn update_page_find_active(
    state: &mut PageFindState,
    route: AppRoute,
    direction: PageFindDirection,
    matches: &[PageFindMatch],
) {
    let route_state = state.route_state_mut(route);
    let match_count = matches.len();
    let next = match (route_state.active.as_ref().map(|m| m.index), direction) {
        (Some(index), PageFindDirection::Next) => (index + 1) % match_count,
        (Some(0), PageFindDirection::Previous) => match_count - 1,
        (Some(index), PageFindDirection::Previous) => (index - 1).min(match_count - 1),
        (None, PageFindDirection::Next) => 0,
        (None, PageFindDirection::Previous) => match_count - 1,
    };
    *route_state = route_state.clone().with_data(data! {
        active: Some(matches[next].clone()),
        scroll_request: route_state.scroll_request.wrapping_add(1),
    });
}

/// A summary can lose a match before an old row. Follow the occurrence
/// in that row even when its number changes.
#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|found| matches.get(found.index) == Some(found)))]
fn resolve_page_find_match(
    state: &PageFindRouteState,
    content: &PageFindContent,
    matches: &[PageFindMatch],
) -> Option<PageFindMatch> {
    let active = state.active.as_ref()?;
    let old = state.result_content.as_ref()?;
    if old == content {
        return matches
            .get(active.index)
            .filter(|found| *found == active)
            .cloned();
    }
    if old.leaves.get(active.leaf.0)?.text != content.leaves.get(active.leaf.0)?.text {
        return None;
    }
    matches
        .iter()
        .find(|found| found.leaf == active.leaf && found.range == active.range)
        .cloned()
}

#[requires(true)]
#[ensures(state.route_state(route).active.as_ref().is_none_or(|m| matches.get(m.index) == Some(m)))]
fn sync_page_find_result_content(
    state: &mut PageFindState,
    route: AppRoute,
    content: Option<PageFindContent>,
    matches: &[PageFindMatch],
) {
    let current = state.route_state_mut(route);
    let active = content
        .as_ref()
        .and_then(|next| resolve_page_find_match(current, next, matches));
    *current = current
        .clone()
        .with_data(data! { result_content: content, active: active });
}

#[requires(true)]
#[ensures(route_state.active.is_none())]
fn reset_page_find_active(route_state: &mut PageFindRouteState) {
    if route_state.active.is_some() {
        *route_state = route_state.clone().with_data(data! {active: None});
    }
}

#[invariant(active.is_none() || (!query.is_empty() && result_content.is_some()))]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct PageFindRouteState {
    query: String,
    active: Option<PageFindMatch>,
    /// The searchable content of the active occurrence.
    result_content: Option<PageFindContent>,
    scroll_request: u64,
}

/// The position of one searchable leaf in its frozen `PageFindView`.
///
/// Leaf IDs are dense and follow document order. They mean something only
/// together with the view that assigned them.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct PageFindLeafId(usize);

#[invariant(byte_start <= byte_end)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PageFindTextRange {
    byte_start: usize,
    byte_end: usize,
}

/// One piece of a result: the part of the result that lies in one leaf.
#[invariant(range.byte_start < range.byte_end)]
#[derive(Debug, Clone, PartialEq, Eq)]
struct PageFindMatch {
    leaf: PageFindLeafId,
    range: PageFindTextRange,
    index: usize,
}

/// The search form of one leaf, as the find index sees it.
#[invariant(!text.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
struct PageFindLeafEntry {
    id: PageFindLeafId,
    text: Rc<str>,
    /// The leaf continues the run of the leaf before it, so a result can
    /// cross the boundary between them.
    joins_previous: bool,
    /// The leaf is one drawn object, such as a math formula. A result can
    /// include it only as a part of a result that crosses into a neighbour.
    crossing_only: bool,
}

/// The searchable leaves of one page view, in document order.
///
/// Find compares this content exactly, not by a hash, to decide whether a
/// new result list is still the one that the active match counts in.
#[invariant(leaves.first().is_none_or(|leaf| !leaf.joins_previous))]
#[expensive_invariant(leaves.iter().enumerate().all(|(position, leaf)| leaf.id == PageFindLeafId(position)))]
#[derive(Debug, Clone, Default)]
struct PageFindContent {
    leaves: Rc<[PageFindLeafEntry]>,
}

impl PartialEq for PageFindContent {
    #[requires(true)]
    #[ensures(Rc::ptr_eq(&self.leaves, &other.leaves) -> ret)]
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.leaves, &other.leaves) || *self.leaves == *other.leaves
    }
}

impl Eq for PageFindContent {}

#[invariant(!query.is_empty() || matches.is_empty())]
#[invariant(pieces_by_leaf.len() == content.leaves.len())]
#[expensive_invariant(matches.iter().enumerate().all(|(expected, page_match)| page_match.index == expected))]
#[expensive_invariant(pieces_by_leaf.iter().enumerate().all(|(leaf, pieces)| {
    let text = &content.leaves[leaf].text;
    pieces.iter().all(|piece| {
        piece.leaf == PageFindLeafId(leaf)
            && piece.index < matches.len()
            && piece.range.byte_end <= text.len()
            && text.is_char_boundary(piece.range.byte_start)
            && text.is_char_boundary(piece.range.byte_end)
    }) && pieces.windows(2).all(|pair| pair[0].range.byte_end <= pair[1].range.byte_start)
}))]
#[expensive_invariant(matches.iter().all(|page_match| pieces_by_leaf[page_match.leaf.0].contains(page_match)))]
#[derive(Debug, Clone, PartialEq, Eq)]
struct PageFindIndex {
    query: String,
    content: PageFindContent,
    /// The first piece of each result, in navigation order. A result that
    /// crosses leaves has more pieces in `pieces_by_leaf`.
    matches: Vec<PageFindMatch>,
    /// The pieces in each leaf, ordered and disjoint.
    pieces_by_leaf: Vec<Vec<PageFindMatch>>,
}

/// What a page needs to draw its find marks: the index of the current
/// snapshot and the active result.
#[invariant(active_index.is_none_or(|active| index.as_ref().is_some_and(|index| active < index.matches.len())))]
#[derive(Debug, Clone, Default)]
struct PageFindPaint {
    index: Option<Rc<PageFindIndex>>,
    active_index: Option<usize>,
}

impl PartialEq for PageFindPaint {
    #[requires(true)]
    #[ensures(true)]
    fn eq(&self, other: &Self) -> bool {
        self.active_index == other.active_index
            && match (&self.index, &other.index) {
                (None, None) => true,
                (Some(left), Some(right)) => Rc::ptr_eq(left, right) || left == right,
                _ => false,
            }
    }
}

impl Eq for PageFindPaint {}

impl PageFindPaint {
    /// Paint `index` with the active match of `route_state`, if the route
    /// state still counts in the same content.
    #[requires(true)]
    #[ensures(ret.match_count() == old(index.matches.len()))]
    fn new(index: Rc<PageFindIndex>, route_state: &PageFindRouteState) -> Self {
        let active_index = resolve_page_find_match(route_state, &index.content, &index.matches)
            .map(|found| found.index);
        new!(PageFindPaint {
            index: Some(index),
            active_index,
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn match_count(&self) -> usize {
        self.index.as_ref().map_or(0, |index| index.matches.len())
    }

    #[requires(true)]
    #[ensures(true)]
    fn query(&self) -> &str {
        self.index.as_ref().map_or("", |index| index.query.as_str())
    }

    /// The pieces of results inside one leaf, ordered and disjoint.
    #[requires(true)]
    #[ensures(leaf.is_none() -> ret.is_empty())]
    #[expensive_ensures(ret.iter().all(|piece| Some(piece.leaf) == leaf))]
    fn pieces(&self, leaf: Option<PageFindLeafId>) -> &[PageFindMatch] {
        match (&self.index, leaf) {
            (Some(index), Some(leaf)) => index
                .pieces_by_leaf
                .get(leaf.0)
                .map(Vec::as_slice)
                .unwrap_or(&[]),
            _ => &[],
        }
    }
}

/// Counts of page find work. The growth tests read them to show that each
/// step does work in proportion to the number of leaves, and that a step
/// with nothing new to do does none.
#[cfg(test)]
#[invariant(true)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct PageFindWork {
    /// Leaf IDs assigned by `freeze_page_find_view`.
    id_assignments: usize,
    /// Calls of `page_find_view_content`.
    projections: usize,
    /// Leaves read by `page_find_view_content`.
    projected_leaves: usize,
    /// Leaves read by `build_page_find_index`, counted at each read.
    indexed_leaves: usize,
    /// Pieces that `build_page_find_index` puts into the lists of their
    /// leaves, counted at each insertion.
    piece_insertions: usize,
    /// Calls of the text matcher.
    matcher_calls: usize,
}

#[cfg(test)]
impl PageFindWork {
    /// No work. A `thread_local!` initialiser must be `const` (#1335), and
    /// `Default::default` is not a `const fn`.
    const ZERO: Self = Self {
        id_assignments: 0,
        projections: 0,
        projected_leaves: 0,
        indexed_leaves: 0,
        piece_insertions: 0,
        matcher_calls: 0,
    };
}

#[cfg(test)]
thread_local! {
    static PAGE_FIND_WORK: std::cell::Cell<PageFindWork> =
        const { std::cell::Cell::new(PageFindWork::ZERO) };
}

/// Read and reset the work counts of this thread.
#[cfg(test)]
#[requires(true)]
#[ensures(PAGE_FIND_WORK.with(|work| work.get()) == PageFindWork::default())]
fn take_page_find_work() -> PageFindWork {
    PAGE_FIND_WORK.with(|work| work.take())
}

/// Add `amount` to one count of `PageFindWork`. Builds other than tests
/// count nothing.
macro_rules! count_page_find_work {
    ($field:ident += $amount:expr) => {
        #[cfg(test)]
        PAGE_FIND_WORK.with(|work| {
            let mut counts = work.get();
            counts.$field += $amount;
            work.set(counts);
        });
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
enum PageFindDirection {
    Previous,
    Next,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
enum PageFindRouteQueryUpdate {
    Replace,
    Clear,
}

#[requires(true)]
#[ensures(ret.query.len() == query.len())]
#[ensures(ret.content.leaves.len() == old(content.leaves.len()))]
#[expensive_ensures(ret.query == query)]
#[expensive_ensures(ret.content == old(content.clone()))]
fn build_page_find_index(query: &str, content: PageFindContent) -> PageFindIndex {
    let mut matches = Vec::<PageFindMatch>::new();
    let mut pieces_by_leaf = vec![Vec::<PageFindMatch>::new(); content.leaves.len()];
    if let Some(folded_query) = fold_page_find_query(query) {
        for run in content.leaves.chunk_by(|_, next| next.joins_previous) {
            index_page_find_run(run, &folded_query, &mut matches, &mut pieces_by_leaf);
        }
    }
    new!(PageFindIndex {
        query: query.to_owned(),
        content,
        matches,
        pieces_by_leaf,
    })
}

#[requires(!run.is_empty())]
#[requires(run.last().is_some_and(|leaf| leaf.id.0 < pieces_by_leaf.len()))]
#[expensive_requires(run.iter().all(|leaf| pieces_by_leaf[leaf.id.0].is_empty()))]
#[expensive_requires(run.windows(2).all(|pair| pair[0].id.0 + 1 == pair[1].id.0))]
#[ensures(matches.len() >= old(matches.len()))]
#[expensive_ensures(matches.iter().enumerate().skip(old(matches.len())).all(|(index, hit)| {
    hit.index == index && pieces_by_leaf[hit.leaf.0].contains(hit)
}))]
#[expensive_ensures(run.iter().all(|leaf| pieces_by_leaf[leaf.id.0].windows(2).all(|pair| pair[0].range.byte_end <= pair[1].range.byte_start)))]
fn index_page_find_run(
    run: &[PageFindLeafEntry],
    query: &FoldedPageFindQuery,
    matches: &mut Vec<PageFindMatch>,
    pieces_by_leaf: &mut [Vec<PageFindMatch>],
) {
    if let [leaf] = run {
        count_page_find_work!(indexed_leaves += 1);
        if !leaf.crossing_only {
            for range in page_find_match_ranges(&leaf.text, query) {
                let index = matches.len();
                let page_match = new!(PageFindMatch {
                    leaf: leaf.id,
                    range,
                    index,
                });
                count_page_find_work!(piece_insertions += 1);
                pieces_by_leaf[leaf.id.0].push(page_match.clone());
                matches.push(page_match);
            }
        }
        return;
    }

    let mut text = String::new();
    let mut starts = Vec::with_capacity(run.len() + 1);
    let mut contained = Vec::new();
    for leaf in run {
        count_page_find_work!(indexed_leaves += 1);
        let start = text.len();
        starts.push(start);
        text.push_str(&leaf.text);
        if !leaf.crossing_only {
            contained.extend(page_find_match_ranges(&leaf.text, query).into_iter().map(
                |range| new!(PageFindTextRange {
                    byte_start: start + range.byte_start,
                    byte_end: start + range.byte_end,
                }),
            ));
        }
    }
    starts.push(text.len());

    // Keep matches inside a single leaf even if a match across a boundary
    // would overlap them. Search the gaps for those extra matches.
    let mut ranges = Vec::new();
    let mut cursor = 0;
    for range in contained.into_iter().chain(std::iter::once(new!(PageFindTextRange {
        byte_start: text.len(),
        byte_end: text.len(),
    }))) {
        let first_cut = starts.partition_point(|start| *start <= cursor);
        if starts.get(first_cut).is_some_and(|start| *start < range.byte_start) {
            ranges.extend(
                page_find_match_ranges_where(&text[cursor..range.byte_start], query, |found| {
                    let start = cursor + found.byte_start;
                    let end = cursor + found.byte_end;
                    let cut = starts.partition_point(|boundary| *boundary <= start);
                    starts.get(cut).is_some_and(|boundary| *boundary < end)
                })
                .into_iter()
                .map(|found| new!(PageFindTextRange {
                    byte_start: cursor + found.byte_start,
                    byte_end: cursor + found.byte_end,
                })),
            );
        }
        if range.byte_start < range.byte_end {
            ranges.push(range);
        }
        cursor = range.byte_end;
    }

    for range in ranges {
        let index = matches.len();
        let first = starts.partition_point(|start| *start <= range.byte_start) - 1;
        for (leaf, bounds) in run[first..].iter().zip(starts[first..].windows(2)) {
            let start = range.byte_start.max(bounds[0]);
            let end = range.byte_end.min(bounds[1]);
            if start >= end {
                break;
            }
            let piece = new!(PageFindMatch {
                leaf: leaf.id,
                range: new!(PageFindTextRange {
                    byte_start: start - bounds[0],
                    byte_end: end - bounds[0],
                }),
                index,
            });
            if matches.len() == index {
                matches.push(piece.clone());
            }
            count_page_find_work!(piece_insertions += 1);
            pieces_by_leaf[leaf.id.0].push(piece);
        }
    }
}

#[requires(true)]
#[expensive_ensures(ret.iter().all(|range| range.byte_start < range.byte_end))]
fn page_find_match_ranges(text: &str, query: &FoldedPageFindQuery) -> Vec<PageFindTextRange> {
    page_find_match_ranges_where(text, query, |_| true)
}

#[requires(true)]
#[expensive_ensures(ret.iter().all(|range| range.byte_start < range.byte_end))]
#[expensive_ensures(ret.iter().all(|range| text.is_char_boundary(range.byte_start) && text.is_char_boundary(range.byte_end)))]
#[expensive_ensures(ret.windows(2).all(|pair| pair[0].byte_end <= pair[1].byte_start))]
fn page_find_match_ranges_where(
    text: &str,
    query: &FoldedPageFindQuery,
    accept: impl Fn(PageFindTextRange) -> bool,
) -> Vec<PageFindTextRange> {
    count_page_find_work!(matcher_calls += 1);
    if text.is_empty() {
        return Vec::new();
    }
    let normalized_text = normalized_page_find_text(text);
    let query = query.folded.as_str();

    let mut ranges = Vec::<PageFindTextRange>::new();
    let mut search_start = 0;
    while search_start <= normalized_text.text.len() {
        let Some(relative_start) = normalized_text.text[search_start..].find(query) else {
            break;
        };
        let normalized_start = search_start + relative_start;
        let normalized_end = normalized_start + query.len();
        if let Some(range) = original_range_for_normalized_match(
            &normalized_text.spans,
            normalized_start,
            normalized_end,
        ) && ranges.last().is_none_or(|previous| previous.byte_end <= range.byte_start)
            && accept(range)
        {
            ranges.push(range);
            search_start = normalized_end;
        } else {
            // An excluded match can overlap a match that starts later.
            search_start = normalized_start
                + normalized_text.text[normalized_start..]
                    .chars()
                    .next()
                    .expect("a match of a non-empty query starts with a character")
                    .len_utf8();
        }
    }
    ranges
}

/// A find query after the page-find fold. Only `fold_page_find_query` makes
/// one, so a query always goes through the same fold as the page text. An
/// empty query finds nothing, so it has no folded form.
#[invariant(!folded.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
struct FoldedPageFindQuery {
    folded: String,
}

#[requires(true)]
#[ensures(ret.is_some() == !query.is_empty())]
#[expensive_ensures(ret.as_ref().is_none_or(|ret| ret.folded == normalized_page_find_text(query).text))]
fn fold_page_find_query(query: &str) -> Option<FoldedPageFindQuery> {
    let folded = normalized_page_find_text(query).into_data().text;
    (!folded.is_empty()).then(|| new!(FoldedPageFindQuery { folded }))
}

/// Page text after the page-find fold, with a map from each folded
/// character back to the source characters that it came from.
///
/// The spans tile the folded text one character at a time. In the source
/// text, the spans tile it one fold segment at a time: the characters that
/// one segment folds to all map to the whole segment.
#[expensive_invariant(spans.first().is_none_or(|span| span.normalized_start == 0 && span.original_start == 0))]
#[expensive_invariant(spans.last().map_or(0, |span| span.normalized_end) == text.len())]
#[expensive_invariant(spans.iter().all(|span| {
    text.get(span.normalized_start..span.normalized_end)
        .is_some_and(|character| character.chars().count() == 1)
}))]
#[expensive_invariant(spans.windows(2).all(|pair| {
    pair[0].normalized_end == pair[1].normalized_start
        && (pair[0].original_end == pair[1].original_start
            || (pair[0].original_start, pair[0].original_end)
                == (pair[1].original_start, pair[1].original_end))
}))]
#[derive(Debug, Clone, PartialEq, Eq)]
struct NormalizedPageFindText {
    text: String,
    spans: Vec<NormalizedPageFindCharSpan>,
}

#[invariant(normalized_start < normalized_end)]
#[invariant(original_start < original_end)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct NormalizedPageFindCharSpan {
    normalized_start: usize,
    normalized_end: usize,
    original_start: usize,
    original_end: usize,
}

/// Folds text for page find: Unicode compatibility normalization (NFKC),
/// then lowercase. This is the only fold. The page text and the query both
/// go through it, so they cannot fold differently.
///
/// NFKC maps compatibility variants to their plain form: `𝑥` to `x`, `²` to
/// `2`, `ﬁ` to `fi`, and a fullwidth `Ａ` to `A`. It also composes a letter
/// and its combining marks, so `á` stays one character and a plain `a` does
/// not find it, whether the source spells `á` as one code point or as `a`
/// with a combining acute.
///
/// NFKC can join neighbouring characters, so the fold works on segments.
/// A segment joins the next source character only when NFKC can move or
/// compose across that point: the character starts with a mark, or it starts
/// with a starter that really composes with the starter that ends the
/// segment so far (see `PageFindFoldStart`). Every folded character of a
/// segment maps back to the whole segment, so a hit highlights each source
/// character that it covers in full, and no more.
///
/// The fold stays linear. The text whose NFKC is still open restarts at one
/// character after each composition, and the NFKC that tests a composition
/// is the one that the segment emits when it closes.
#[requires(true)]
#[ensures(ret.text.is_empty() == text.is_empty())]
#[ensures(ret.spans.last().map_or(0, |span| span.original_end) == text.len())]
#[expensive_ensures({
    use unicode_normalization::UnicodeNormalization;
    ret.text == text.nfkc().flat_map(char::to_lowercase).collect::<String>()
})]
#[expensive_ensures(page_find_fold_segments_are_exact(text, &ret))]
fn normalized_page_find_text(text: &str) -> NormalizedPageFindText {
    use unicode_normalization::UnicodeNormalization;
    use unicode_normalization::char::{canonical_combining_class, compose};

    let mut folded = data!(NormalizedPageFindText {
        text: String::with_capacity(text.len()),
        spans: Vec::with_capacity(text.len()),
    });
    let mut segment_start = 0;
    // NFKC of the current segment splits into a settled part, which later
    // characters can no longer change, and NFKC of `open`. After a
    // composition, `open` restarts at the composed starter: a starter blocks
    // every later character from what comes before it.
    let mut settled = String::new();
    let mut open = String::new();
    let mut open_nfkc = String::new();
    for (index, character) in text.char_indices() {
        let joins = index == 0
            || match *page_find_fold_start(character).as_data() {
                data!(PageFindFoldStart::NonStarter) => true,
                data!(PageFindFoldStart::IndependentStarter) => {
                    open_nfkc.clear();
                    open_nfkc.extend(open.nfkc());
                    false
                }
                data!(PageFindFoldStart::ComposableStarter { first }) => {
                    open_nfkc.clear();
                    open_nfkc.extend(open.nfkc());
                    // `first` follows the last character of `open_nfkc`
                    // directly, so it composes only with that character,
                    // and only if that character is a starter.
                    match open_nfkc.chars().next_back() {
                        Some(last)
                            if canonical_combining_class(last) == 0
                                && compose(last, first).is_some() =>
                        {
                            settled.push_str(&open_nfkc[..open_nfkc.len() - last.len_utf8()]);
                            open.clear();
                            open.push(last);
                            true
                        }
                        _ => false,
                    }
                }
            };
        if !joins {
            push_page_find_fold_segment(&mut folded, segment_start, index, &settled, &open_nfkc);
            segment_start = index;
            settled.clear();
            open.clear();
        }
        open.push(character);
    }
    if !text.is_empty() {
        open_nfkc.clear();
        open_nfkc.extend(open.nfkc());
        push_page_find_fold_segment(&mut folded, segment_start, text.len(), &settled, &open_nfkc);
    }
    NormalizedPageFindText::from_data(folded)
}

/// Appends the fold of one segment, the source bytes
/// `original_start..original_end`, whose NFKC is `settled` then `open_nfkc`.
#[requires(original_start < original_end)]
#[requires(!settled.is_empty() || !open_nfkc.is_empty())]
#[ensures(folded.text.len() > old(folded.text.len()))]
#[ensures(folded.spans.last().is_some_and(|span| span.original_end == original_end))]
fn push_page_find_fold_segment(
    folded: &mut NormalizedPageFindTextData,
    original_start: usize,
    original_end: usize,
    settled: &str,
    open_nfkc: &str,
) {
    for character in settled
        .chars()
        .chain(open_nfkc.chars())
        .flat_map(char::to_lowercase)
    {
        let normalized_start = folded.text.len();
        folded.text.push(character);
        folded.spans.push(new!(NormalizedPageFindCharSpan {
            normalized_start,
            normalized_end: folded.text.len(),
            original_start,
            original_end,
        }));
    }
}

/// Tells whether each fold segment of `folded` is exact. A segment folds to
/// exactly the folded characters that map to it. A source character inside
/// a segment that starts with a starter really composes with the text
/// before it: NFKC of the segment differs from NFKC of the two parts on
/// either side of that character. So a segment is never wider than NFKC
/// makes it. A mark stays with the text before it, because canonical
/// reordering can move a later mark across it.
#[requires(true)]
#[ensures(true)]
fn page_find_fold_segments_are_exact(text: &str, folded: &NormalizedPageFindText) -> bool {
    use unicode_normalization::UnicodeNormalization;

    folded
        .spans
        .chunk_by(|left, right| {
            (left.original_start, left.original_end) == (right.original_start, right.original_end)
        })
        .all(|segment_spans| {
            let (first, last) = (&segment_spans[0], &segment_spans[segment_spans.len() - 1]);
            let segment = &text[first.original_start..first.original_end];
            folded.text[first.normalized_start..last.normalized_end]
                .chars()
                .eq(segment.nfkc().flat_map(char::to_lowercase))
                && segment.char_indices().skip(1).all(|(split, character)| {
                    matches!(
                        page_find_fold_start(character).as_data(),
                        data!(PageFindFoldStart::NonStarter)
                    )
                        || !segment[..split]
                            .nfkc()
                            .chain(segment[split..].nfkc())
                            .eq(segment.nfkc())
                })
        })
}

/// How a source character can join the text before it under NFKC. It
/// depends on the first character of its compatibility decomposition, so a
/// compatibility variant such as `𝑥` behaves like the plain letter that it
/// decomposes to.
#[invariant(::IndependentStarter => true)]
#[invariant(::ComposableStarter { first } => unicode_normalization::char::canonical_combining_class(*first) == 0)]
#[invariant(::NonStarter => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PageFindFoldStart {
    /// The first character is a starter (combining class 0) with NFKC quick
    /// check other than `Maybe`. NFKC never joins it to the text before it:
    /// canonical reordering never moves a mark across a starter, a starter
    /// blocks every later character from composing with an earlier one, and
    /// quick check `Maybe` marks exactly the characters that can come second
    /// in a composition (UAX #15, "Detecting Normalization Forms").
    IndependentStarter,
    /// The first character is a starter with quick check `Maybe`, such as a
    /// Hangul vowel jamo. It joins the text before it only if that text, in
    /// NFKC, ends in a starter that composes with `first`.
    ComposableStarter { first: char },
    /// The first character is a mark (combining class above 0). It always
    /// stays with the text before it: canonical reordering can move it, or
    /// a later mark, across that point.
    NonStarter,
}

#[requires(true)]
#[ensures(character.is_ascii() -> matches!(ret.as_data(), data!(PageFindFoldStart::IndependentStarter)))]
fn page_find_fold_start(character: char) -> PageFindFoldStart {
    let mut first = None;
    unicode_normalization::char::decompose_compatible(character, |decomposed| {
        first.get_or_insert(decomposed);
    });
    let first = first.expect("a decomposition is never empty");
    if unicode_normalization::char::canonical_combining_class(first) != 0 {
        new!(PageFindFoldStart::NonStarter)
    } else if unicode_normalization::is_nfkc_quick(std::iter::once(first))
        == unicode_normalization::IsNormalized::Maybe
    {
        new!(PageFindFoldStart::ComposableStarter { first })
    } else {
        new!(PageFindFoldStart::IndependentStarter)
    }
}

#[requires(normalized_start < normalized_end)]
#[ensures(ret.is_none_or(|range| range.byte_start < range.byte_end))]
fn original_range_for_normalized_match(
    spans: &[NormalizedPageFindCharSpan],
    normalized_start: usize,
    normalized_end: usize,
) -> Option<PageFindTextRange> {
    let first = spans
        .iter()
        .find(|span| span.normalized_end > normalized_start)?;
    let last = spans
        .iter()
        .rev()
        .find(|span| span.normalized_start < normalized_end)?;
    Some(new!(PageFindTextRange {
        byte_start: first.original_start,
        byte_end: last.original_end,
    }))
}

// The page view.

/// Decorates the drawn children of one container: an element, a link, a
/// class or a handler. It receives the children as one element in their
/// order, and cannot add searchable text.
type PageFindWrap = Rc<dyn Fn(Element) -> Element>;

/// Draws content that takes no part in Find.
type PageFindDraw = Rc<dyn Fn() -> Element>;

/// Why a region of a page view takes no part in Find.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PageFindExclusion {
    /// An input, a select or another control whose value the user edits.
    Control,
    /// A decorative icon or glyph.
    Icon,
    /// A tooltip or another copy of text that the page shows elsewhere.
    Tooltip,
    /// A hidden copy that only measures layout.
    LayoutProbe,
    /// A formula without a search spelling.
    Math,
    /// Visible chrome that page find has never searched, such as a table
    /// heading.
    Chrome,
}

/// One node of a page view.
///
/// A `Run` lets a result cross the boundaries between its leaves. Its runs
/// do not nest: a `Run` inside a `Run` starts a new run, and the outer run
/// starts again after it. Every list of children, decoration and key is
/// valid, and a leaf carries its own invariant.
#[invariant(::Leaf(_) => true)]
#[invariant(::Seq(_) => true)]
#[invariant(::Run(_) => true)]
#[invariant(::Wrap { .. } => true)]
#[invariant(::Keyed { .. } => true)]
#[invariant(::Excluded { .. } => true)]
#[derive(Clone)]
enum PageFindNode {
    Leaf(PageFindLeaf),
    Seq(Vec<PageFindNode>),
    Run(Vec<PageFindNode>),
    Wrap {
        wrap: PageFindWrap,
        child: Box<PageFindNode>,
    },
    Keyed {
        key: String,
        child: Box<PageFindNode>,
    },
    Excluded {
        purpose: PageFindExclusion,
        draw: PageFindDraw,
    },
}

/// One searchable occurrence of displayed text.
///
/// The leaf draws exactly `text`. A composite leaf draws it in fragments,
/// each with its own decoration, and a math leaf draws an object whose
/// search spelling is `text`.
#[invariant(text.is_empty() -> id.is_none())]
#[invariant(match &form {
    PageFindLeafForm::Composite(fragments) => fragments.last().is_some_and(|last| last.byte_end == text.len())
        && fragments.first().is_some_and(|first| first.byte_end > 0),
    PageFindLeafForm::Plain | PageFindLeafForm::Math(_) | PageFindLeafForm::SearchableMath(_) => true,
})]
#[expensive_invariant(match &form {
    PageFindLeafForm::Composite(fragments) => fragments.windows(2).all(|pair| pair[0].byte_end < pair[1].byte_end)
        && fragments.iter().all(|fragment| text.is_char_boundary(fragment.byte_end)),
    PageFindLeafForm::Plain | PageFindLeafForm::Math(_) | PageFindLeafForm::SearchableMath(_) => true,
})]
#[derive(Clone)]
struct PageFindLeaf {
    id: Option<PageFindLeafId>,
    text: Rc<str>,
    form: PageFindLeafForm,
}

/// How a leaf draws its text. The leaf that holds the form checks that the
/// fragments of a composite cover its text.
#[invariant(::Plain => true)]
#[invariant(::Composite(_) => true)]
#[invariant(::Math(_) => true)]
#[invariant(::SearchableMath(_) => true)]
#[derive(Clone)]
enum PageFindLeafForm {
    Plain,
    Composite(Vec<PageFindFragment>),
    Math(PageFindDraw),
    SearchableMath(PageFindDraw),
}

/// One fragment of a composite leaf. It covers the bytes from the end of
/// the fragment before it to `byte_end`.
#[invariant(*byte_end > 0)]
#[derive(Clone)]
struct PageFindFragment {
    byte_end: usize,
    wrap: Option<PageFindWrap>,
}

#[requires(true)]
#[ensures(true)]
fn page_find_text(text: impl Into<Rc<str>>) -> PageFindNode {
    PageFindNode::Leaf(new!(PageFindLeaf {
        id: None,
        text: text.into(),
        form: PageFindLeafForm::Plain,
    }))
}

/// A leaf drawn in fragments that a result treats as one string.
///
/// Empty fragments draw nothing and are left out.
#[requires(true)]
#[ensures(true)]
fn page_find_composite(fragments: Vec<(String, Option<PageFindWrap>)>) -> PageFindNode {
    let mut text = String::new();
    let mut parts = Vec::with_capacity(fragments.len());
    for (fragment, wrap) in fragments {
        if fragment.is_empty() {
            continue;
        }
        text.push_str(&fragment);
        parts.push(new!(PageFindFragment {
            byte_end: text.len(),
            wrap,
        }));
    }
    if parts.is_empty() {
        return page_find_text("");
    }
    PageFindNode::Leaf(new!(PageFindLeaf {
        id: None,
        text: Rc::from(text),
        form: PageFindLeafForm::Composite(parts),
    }))
}

/// A drawn object, such as a formula, with its search spelling.
#[requires(true)]
#[ensures(true)]
fn page_find_math(search: impl Into<Rc<str>>, draw: impl Fn() -> Element + 'static) -> PageFindNode {
    PageFindNode::Leaf(new!(PageFindLeaf {
        id: None,
        text: search.into(),
        form: PageFindLeafForm::Math(Rc::new(draw)),
    }))
}

/// A drawn formula whose own text and crossing matches are searchable.
#[requires(true)]
#[ensures(true)]
fn page_find_searchable_math(
    search: impl Into<Rc<str>>,
    draw: impl Fn() -> Element + 'static,
) -> PageFindNode {
    PageFindNode::Leaf(new!(PageFindLeaf {
        id: None,
        text: search.into(),
        form: PageFindLeafForm::SearchableMath(Rc::new(draw)),
    }))
}

#[requires(true)]
#[ensures(true)]
fn page_find_wrap(child: PageFindNode, wrap: impl Fn(Element) -> Element + 'static) -> PageFindNode {
    PageFindNode::Wrap {
        wrap: Rc::new(wrap),
        child: Box::new(child),
    }
}

#[requires(true)]
#[ensures(true)]
fn page_find_seq(children: Vec<PageFindNode>) -> PageFindNode {
    PageFindNode::Seq(children)
}

#[requires(true)]
#[ensures(true)]
fn page_find_run(children: Vec<PageFindNode>) -> PageFindNode {
    PageFindNode::Run(children)
}

#[requires(true)]
#[ensures(true)]
fn page_find_keyed(key: impl Into<String>, child: PageFindNode) -> PageFindNode {
    PageFindNode::Keyed {
        key: key.into(),
        child: Box::new(child),
    }
}

#[requires(true)]
#[ensures(true)]
fn page_find_excluded(
    purpose: PageFindExclusion,
    draw: impl Fn() -> Element + 'static,
) -> PageFindNode {
    PageFindNode::Excluded {
        purpose,
        draw: Rc::new(draw),
    }
}

#[requires(true)]
#[ensures(true)]
fn page_find_empty() -> PageFindNode {
    PageFindNode::Seq(Vec::new())
}

/// A frozen page view: every nonempty leaf has its ID.
#[expensive_invariant({
    let mut ids = Vec::new();
    page_find_node_leaf_ids(&root, &mut ids);
    ids.len() == *leaf_count && ids.iter().enumerate().all(|(position, id)| *id == PageFindLeafId(position))
})]
#[derive(Clone)]
struct PageFindView {
    root: Rc<PageFindNode>,
    leaf_count: usize,
}

impl PartialEq for PageFindView {
    /// Two views are the same only if they are the same frozen snapshot.
    /// Their decorations are closures, so equal text does not make two
    /// views draw the same page.
    #[requires(true)]
    #[ensures(true)]
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.root, &other.root)
    }
}

/// The searchable structure of a node: its leaves, runs, keys and the
/// purpose of each excluded region. Decorations are not shown.
impl fmt::Debug for PageFindNode {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PageFindNode::Leaf(leaf) => formatter
                .debug_struct("Leaf")
                .field("id", &leaf.id)
                .field("text", &leaf.text)
                .finish_non_exhaustive(),
            PageFindNode::Seq(children) => formatter.debug_tuple("Seq").field(children).finish(),
            PageFindNode::Run(children) => formatter.debug_tuple("Run").field(children).finish(),
            PageFindNode::Wrap { child, .. } => formatter.debug_tuple("Wrap").field(child).finish(),
            PageFindNode::Keyed { key, child } => formatter
                .debug_struct("Keyed")
                .field("key", key)
                .field("child", child)
                .finish(),
            PageFindNode::Excluded { purpose, .. } => formatter
                .debug_struct("Excluded")
                .field("purpose", purpose)
                .finish_non_exhaustive(),
        }
    }
}

impl fmt::Debug for PageFindView {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PageFindView")
            .field("leaf_count", &self.leaf_count)
            .field("root", &self.root)
            .finish()
    }
}

/// Every leaf ID of a node, in document order.
#[requires(true)]
#[ensures(ids.len() >= old(ids.len()))]
fn page_find_node_leaf_ids(node: &PageFindNode, ids: &mut Vec<PageFindLeafId>) {
    match node {
        PageFindNode::Leaf(leaf) => ids.extend(leaf.id),
        PageFindNode::Seq(children) | PageFindNode::Run(children) => {
            for child in children {
                page_find_node_leaf_ids(child, ids);
            }
        }
        PageFindNode::Wrap { child, .. } | PageFindNode::Keyed { child, .. } => {
            page_find_node_leaf_ids(child, ids)
        }
        PageFindNode::Excluded { .. } => {}
    }
}

/// Give each nonempty leaf its ID, in document order.
#[requires(true)]
#[ensures(true)]
fn freeze_page_find_view(root: PageFindNode) -> PageFindView {
    let mut next = 0;
    let root = freeze_page_find_node(root, &mut next);
    new!(PageFindView {
        root: Rc::new(root),
        leaf_count: next,
    })
}

#[requires(true)]
#[ensures(*next >= old(*next))]
fn freeze_page_find_node(node: PageFindNode, next: &mut usize) -> PageFindNode {
    match node {
        PageFindNode::Leaf(leaf) => {
            if leaf.text.is_empty() {
                return PageFindNode::Leaf(leaf);
            }
            let id = PageFindLeafId(*next);
            *next += 1;
            count_page_find_work!(id_assignments += 1);
            PageFindNode::Leaf(leaf.with_data(data! { id: Some(id) }))
        }
        PageFindNode::Seq(children) => PageFindNode::Seq(
            children
                .into_iter()
                .map(|child| freeze_page_find_node(child, next))
                .collect(),
        ),
        PageFindNode::Run(children) => PageFindNode::Run(
            children
                .into_iter()
                .map(|child| freeze_page_find_node(child, next))
                .collect(),
        ),
        PageFindNode::Wrap { wrap, child } => PageFindNode::Wrap {
            wrap,
            child: Box::new(freeze_page_find_node(*child, next)),
        },
        PageFindNode::Keyed { key, child } => PageFindNode::Keyed {
            key,
            child: Box::new(freeze_page_find_node(*child, next)),
        },
        excluded @ PageFindNode::Excluded { .. } => excluded,
    }
}

/// The search content of a frozen view: its leaves, their run boundaries
/// and their kinds, in the order that the view draws them.
#[requires(true)]
#[ensures(ret.leaves.len() == view.leaf_count)]
fn page_find_view_content(view: &PageFindView) -> PageFindContent {
    count_page_find_work!(projections += 1);
    let mut leaves = Vec::with_capacity(view.leaf_count);
    let mut run = PageFindRunState::default();
    collect_page_find_node_content(&view.root, &mut run, &mut leaves);
    new!(PageFindContent {
        leaves: Rc::from(leaves),
    })
}

/// Where the content walk is with respect to runs.
#[invariant(*depth > 0 || !has_leaf)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct PageFindRunState {
    depth: usize,
    has_leaf: bool,
}

#[requires(true)]
#[ensures(leaves.len() >= old(leaves.len()))]
#[ensures(run.depth == old(run.depth))]
fn collect_page_find_node_content(
    node: &PageFindNode,
    run: &mut PageFindRunState,
    leaves: &mut Vec<PageFindLeafEntry>,
) {
    match node {
        PageFindNode::Leaf(leaf) => {
            if let Some(id) = leaf.id {
                count_page_find_work!(projected_leaves += 1);
                leaves.push(new!(PageFindLeafEntry {
                    id,
                    text: leaf.text.clone(),
                    joins_previous: run.has_leaf,
                    crossing_only: matches!(leaf.form, PageFindLeafForm::Math(_)),
                }));
                *run = new!(PageFindRunState {
                    depth: run.depth,
                    has_leaf: run.depth > 0,
                });
            }
        }
        PageFindNode::Seq(children) => {
            for child in children {
                collect_page_find_node_content(child, run, leaves);
            }
        }
        PageFindNode::Run(children) => {
            let outer = *run;
            *run = new!(PageFindRunState {
                depth: outer.depth + 1,
                has_leaf: false,
            });
            for child in children {
                collect_page_find_node_content(child, run, leaves);
            }
            *run = new!(PageFindRunState {
                depth: outer.depth,
                has_leaf: false,
            });
        }
        PageFindNode::Wrap { child, .. } | PageFindNode::Keyed { child, .. } => {
            collect_page_find_node_content(child, run, leaves)
        }
        PageFindNode::Excluded { .. } => {}
    }
}

mod page_find_presentation {
    use super::*;

    /// A frozen view with the marks to draw on it.
    ///
    /// The paint index must come from this view's content, because its leaf
    /// IDs name this view's leaves. That holds by construction: the fields
    /// are private to this module, `new` builds the index from the view
    /// that it stores, and `with_route_state` keeps both.
    #[invariant(true)]
    #[derive(Debug, Clone, PartialEq)]
    pub(crate) struct PageFindPresentation {
        view: PageFindView,
        paint: PageFindPaint,
    }

    impl PageFindPresentation {
        /// Index `view` for `query`, with no active result. An empty query
        /// needs no content and no matching, so it projects nothing.
        #[requires(true)]
        #[ensures(ret.view == old(view.clone()))]
        #[ensures(ret.paint.active_index.is_none())]
        #[ensures(ret.paint.index.as_ref().map_or(query.is_empty(), |index| index.query.len() == query.len()))]
        #[expensive_ensures(ret.paint.index.as_ref().map_or(query.is_empty(), |index| index.query == query))]
        pub(crate) fn new(view: PageFindView, query: &str) -> Self {
            if query.is_empty() {
                return Self {
                    view,
                    paint: PageFindPaint::default(),
                };
            }
            let content = page_find_view_content(&view);
            let index = Rc::new(build_page_find_index(query, content));
            Self {
                view,
                paint: new!(PageFindPaint {
                    index: Some(index),
                    active_index: None,
                }),
            }
        }

        /// The same view and index, with the active result of
        /// `route_state`. The route state must hold the query that this
        /// presentation indexed.
        #[requires(self.paint.index.as_ref().map_or(route_state.query.is_empty(), |index| index.query.len() == route_state.query.len()))]
        #[expensive_requires(self.paint.index.as_ref().map_or(route_state.query.is_empty(), |index| index.query == route_state.query))]
        #[ensures(ret.view == self.view)]
        #[ensures(ret.paint.match_count() == self.paint.match_count())]
        pub(crate) fn with_route_state(&self, route_state: &PageFindRouteState) -> Self {
            let paint = match &self.paint.index {
                Some(index) => PageFindPaint::new(index.clone(), route_state),
                None => PageFindPaint::default(),
            };
            Self {
                view: self.view.clone(),
                paint,
            }
        }

        /// The same view and index with the active result of
        /// `route_state`, if the route state still holds the query that
        /// this presentation indexed. A timer can run after a new query and
        /// before the memo of the presentation computes again, so its
        /// presentation can be older than the route state.
        #[requires(true)]
        #[ensures(ret.as_ref().is_some_and(|ret| ret.view == self.view) || ret.is_none())]
        #[expensive_ensures(ret.is_some() == self.paint.index.as_ref().map_or(route_state.query.is_empty(), |index| index.query == route_state.query))]
        pub(crate) fn with_current_route_state(
            &self,
            route_state: &PageFindRouteState,
        ) -> Option<Self> {
            let owned = match &self.paint.index {
                Some(index) => index.query == route_state.query,
                None => route_state.query.is_empty(),
            };
            owned.then(|| self.with_route_state(route_state))
        }

        #[requires(true)]
        #[ensures(true)]
        pub(crate) fn view(&self) -> &PageFindView {
            &self.view
        }

        #[requires(true)]
        #[ensures(true)]
        pub(crate) fn paint(&self) -> &PageFindPaint {
            &self.paint
        }
    }
}

use page_find_presentation::PageFindPresentation;

/// The find index and marks of one frozen view under `route_state`,
/// without memos.
#[cfg(test)]
#[requires(true)]
#[ensures(ret.view() == &old(view.clone()))]
fn present_page_find_view(
    view: PageFindView,
    route_state: &PageFindRouteState,
) -> PageFindPresentation {
    PageFindPresentation::new(view, &route_state.query).with_route_state(route_state)
}

/// The scroll that one navigation step asks for: the active result of one
/// presentation of one route.
#[invariant(*active < index.matches.len())]
#[derive(Clone)]
struct PageFindScrollTarget {
    route: AppRoute,
    view: PageFindView,
    index: Rc<PageFindIndex>,
    active: usize,
}

impl PartialEq for PageFindScrollTarget {
    /// Two targets are the same only for the same snapshot of the page and
    /// the same index, not for equal text.
    #[requires(true)]
    #[ensures(ret -> self.active == other.active)]
    fn eq(&self, other: &Self) -> bool {
        self.route == other.route
            && self.view == other.view
            && Rc::ptr_eq(&self.index, &other.index)
            && self.active == other.active
    }
}

/// The active result of `paint` on `view`, if there is one.
#[requires(true)]
#[ensures(ret.as_ref().is_some_and(|target| target.active < paint.match_count()) || ret.is_none())]
fn page_find_scroll_target(
    route: AppRoute,
    view: &PageFindView,
    paint: &PageFindPaint,
) -> Option<PageFindScrollTarget> {
    let index = paint.index.clone()?;
    let active = paint.active_index?;
    Some(new!(PageFindScrollTarget {
        route,
        view: view.clone(),
        index,
        active,
    }))
}

/// The page find of one render of a route: the presentation that the page
/// and the find control draw, and the view memo that it came from.
///
/// An event or a timer can run after a signal of the page changes and before
/// the page draws again. The presentation then still holds the old view. The
/// memo computes the new view when it is read, so `current_view` shows a
/// view that the page has not drawn yet.
#[invariant(true)]
#[derive(Clone)]
struct DrawnPageFind {
    presentation: PageFindPresentation,
    view: Memo<PageFindView>,
}

impl DrawnPageFind {
    #[requires(true)]
    #[ensures(true)]
    fn presentation(&self) -> &PageFindPresentation {
        &self.presentation
    }

    #[requires(true)]
    #[ensures(true)]
    fn paint(&self) -> &PageFindPaint {
        self.presentation.paint()
    }

    #[requires(true)]
    #[ensures(true)]
    fn into_presentation(self) -> PageFindPresentation {
        self.presentation
    }

    /// The view that the page draws next. A plain read of the memo computes
    /// it if a signal of the page changed since the last render.
    #[requires(true)]
    #[ensures(true)]
    fn current_view(&self) -> PageFindView {
        self.view.read().clone()
    }
}

/// Page find for the page of `route`: the frozen view that the page draws,
/// its index under the route's query, and the marks.
///
/// A memo runs `build`, so the view is rebuilt only when a signal that
/// `build` reads changes. A new query or a new active result keeps the view
/// and its leaf IDs, and a new active result also keeps the index. The hook
/// also keeps the route state in step with its results, and scrolls to the
/// active result after a navigation step.
#[requires(true)]
#[ensures(true)]
fn use_page_find_presentation(
    route: Signal<AppRoute>,
    mut state: Signal<PageFindState>,
    build: impl FnMut() -> PageFindView + 'static,
) -> DrawnPageFind {
    let view = use_memo(build);
    let query = use_memo(move || state.read().route_state(*route.read()).query.clone());
    // The view indexed for the query. A new active result reuses it.
    let indexed = use_memo(move || PageFindPresentation::new(view.read().clone(), &query.read()));

    let route_value = *route.read();
    let route_state = state.read().route_state(route_value).clone();
    let presentation = indexed.read().with_route_state(&route_state);
    let paint = presentation.paint();

    // Read the inputs first. An event can change them after this render
    // but before the memo that depends on them runs.
    let drawn = paint.index.clone();
    use_effect(use_reactive(&(route_value, drawn), move |(drawn_route, drawn)| {
        if *route.peek() != drawn_route {
            return;
        }
        let current_view = view.read();
        let current_query = query.read();
        let live = indexed.read();
        let index = live.paint().index.as_deref();
        if live.view() != &*current_view || index != drawn.as_deref() {
            return;
        }
        let current = state.peek().route_state(drawn_route).clone();
        if current.query != *current_query {
            return;
        }
        let content = index.map(|i| i.content.clone());
        if current.result_content != content {
            state.with_mut(|state| {
                sync_page_find_result_content(
                    state,
                    drawn_route,
                    content,
                    index.map_or(&[], |i| i.matches.as_slice()),
                )
            });
        }
    }));

    // A navigation step bumps `scroll_request`. The scroll runs after the
    // page draws the new active mark. It runs only if the request is still
    // the newest one and the page still shows the same presentation with the
    // same active result: a newer step, a new query, new results or another
    // route make it stale.
    // The effect also sees a new target when the page is rebuilt for an
    // unrelated reason. Only a new request on the same route scrolls: the
    // saved request of a route that the user returns to is not a new step,
    // and the page keeps its own scroll position then.
    let initial_request = route_state.scroll_request;
    let mut seen_request = use_hook(|| CopyValue::new((route_value, initial_request)));
    let target = page_find_scroll_target(route_value, presentation.view(), paint);
    use_effect(use_reactive(
        &(route_value, route_state.scroll_request, target),
        move |(route_value, scroll_request, target)| {
            let (seen_route, seen) = *seen_request.peek();
            seen_request.set((route_value, scroll_request));
            if seen_route != route_value || seen == scroll_request {
                return;
            }
            let Some(target) = target else {
                return;
            };
            let active = target.active;
            schedule_page_find_match_scroll(active, move || {
                let route = *route.peek();
                let route_state = state.peek().route_state(route).clone();
                // A later step can come back to the same mark, for example
                // after a wrap. Only the newest request scrolls.
                if route_state.scroll_request != scroll_request {
                    return false;
                }
                // A signal of the page can change after the step and before
                // this timer, and the page then draws a new view. The index
                // memo reads the view memo only when it computes again, so it
                // can still hold the old view. A plain read of the view memo
                // computes the new view, and the scroll is stale.
                if *view.read() != target.view {
                    return false;
                }
                // The index memo can still hold the presentation of an older
                // query, for example after Escape. That presentation is
                // stale, so the scroll is too.
                let Some(current) = indexed.read().with_current_route_state(&route_state) else {
                    return false;
                };
                page_find_scroll_target(route, current.view(), current.paint()).as_ref()
                    == Some(&target)
            });
        },
    ));

    DrawnPageFind { presentation, view }
}

#[requires(true)]
#[ensures(true)]
fn render_page_find_presentation(presentation: &PageFindPresentation) -> Element {
    render_page_find_node(&presentation.view().root, presentation.paint())
}

#[requires(true)]
#[ensures(true)]
fn render_page_find_node(node: &PageFindNode, paint: &PageFindPaint) -> Element {
    match node {
        PageFindNode::Leaf(leaf) => render_page_find_leaf(leaf, paint),
        PageFindNode::Seq(children) | PageFindNode::Run(children) => rsx! {
            for child in children.iter() {
                { render_page_find_node(child, paint) }
            }
        },
        PageFindNode::Wrap { wrap, child } => wrap(render_page_find_node(child, paint)),
        PageFindNode::Keyed { key, child } => rsx! {
            Fragment { key: "{key}", { render_page_find_node(child, paint) } }
        },
        PageFindNode::Excluded { draw, .. } => draw(),
    }
}

#[requires(true)]
#[ensures(true)]
fn render_page_find_leaf(leaf: &PageFindLeaf, paint: &PageFindPaint) -> Element {
    let pieces = paint.pieces(leaf.id);
    match &leaf.form {
        PageFindLeafForm::Plain => {
            let mut cursor = 0;
            render_page_find_text_range(&leaf.text, 0, leaf.text.len(), pieces, &mut cursor, paint)
        }
        PageFindLeafForm::Composite(fragments) => {
            let mut cursor = 0;
            let mut start = 0;
            let mut drawn = Vec::with_capacity(fragments.len());
            for fragment in fragments {
                let content = render_page_find_text_range(
                    &leaf.text,
                    start,
                    fragment.byte_end,
                    pieces,
                    &mut cursor,
                    paint,
                );
                drawn.push(match &fragment.wrap {
                    Some(wrap) => wrap(content),
                    None => content,
                });
                start = fragment.byte_end;
            }
            rsx! {
                for fragment in drawn.into_iter() {
                    {fragment}
                }
            }
        }
        PageFindLeafForm::Math(draw) | PageFindLeafForm::SearchableMath(draw) => {
            // A formula is one drawn object, so a result that reaches into
            // it marks all of it. Each result that does so gets a mark.
            pieces.iter().rev().fold(draw(), |child, piece| {
                render_page_find_mark(paint.active_index, piece.index, child)
            })
        }
    }
}

/// Draw the bytes `start..end` of a leaf with the marks of `pieces`.
///
/// `cursor` is the first piece that can still reach `start`; the draw of
/// one leaf moves it forward only.
#[requires(start <= end && end <= text.len())]
#[requires(text.is_char_boundary(start) && text.is_char_boundary(end), "both slice endpoints must be character boundaries")]
#[requires(*cursor <= pieces.len())]
#[ensures(*cursor >= old(*cursor))]
fn render_page_find_text_range(
    text: &str,
    start: usize,
    end: usize,
    pieces: &[PageFindMatch],
    cursor: &mut usize,
    paint: &PageFindPaint,
) -> Element {
    if start == end {
        return rsx! {};
    }
    let mut drawn = Vec::<(&str, Option<usize>)>::new();
    let mut position = start;
    while let Some(piece) = pieces.get(*cursor) {
        if piece.range.byte_start >= end {
            break;
        }
        let piece_start = piece.range.byte_start.max(position);
        let piece_end = piece.range.byte_end.min(end);
        if piece_start > position {
            drawn.push((&text[position..piece_start], None));
        }
        if piece_start < piece_end {
            drawn.push((&text[piece_start..piece_end], Some(piece.index)));
            position = piece_end;
        }
        if piece.range.byte_end > end {
            break;
        }
        *cursor += 1;
    }
    if position < end {
        drawn.push((&text[position..end], None));
    }
    if let [(text, None)] = drawn.as_slice() {
        return rsx! { "{text}" };
    }
    rsx! {
        for (text, match_index) in drawn.into_iter() {
            if let Some(match_index) = match_index {
                { render_page_find_mark(paint.active_index, match_index, rsx! { "{text}" }) }
            } else {
                "{text}"
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn render_page_find_mark(active_index: Option<usize>, match_index: usize, child: Element) -> Element {
    let active = active_index == Some(match_index);
    let class_name = page_find_mark_class(active);
    rsx! {
        mark {
            class: "{class_name}",
            "data-page-find-match-index": "{match_index}",
            aria_current: if active { "true" } else { "false" },
            {child}
        }
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn page_find_mark_class(active: bool) -> &'static str {
    if active {
        "page-find-hit is-active"
    } else {
        "page-find-hit"
    }
}
