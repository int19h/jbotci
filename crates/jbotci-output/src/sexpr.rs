use crate::budget::ByteLimit;
use crate::styled::{self, StyledBuilder, StyledText, TextStyle};
use bityzba::{invariant, new, requires};

use crate::{
    BracketRenderOptions, BracketSourceConstruct, BracketSourceFragment, BracketSourceFragmentRole,
    BracketSourceRange,
};

/// Whether structured Lojban text keeps grouping brackets or omits them.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextLayout {
    Groups,
    Plain,
}

#[invariant(true)]
#[invariant(::Normal => true)]
#[invariant(::Elided => true)]
#[invariant(::Error => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LeafRole {
    Normal,
    Elided,
    Error,
}

#[invariant(true)]
#[invariant(::Leaf { .. } => true)]
#[invariant(::Node { .. } => true)]
pub(crate) enum SExpr {
    Leaf {
        text: String,
        range: Option<BracketSourceRange>,
        role: LeafRole,
    },
    Node {
        children: Vec<SExpr>,
        range: Option<BracketSourceRange>,
        constructs: Vec<BracketSourceConstruct>,
    },
}

impl Drop for SExpr {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        let Self::Node { children, .. } = self else {
            return;
        };
        let mut pending = std::mem::take(children);
        while let Some(mut node) = pending.pop() {
            if let Self::Node { children, .. } = &mut node {
                pending.append(children);
            }
        }
    }
}

impl Clone for SExpr {
    #[requires(true)]
    #[ensures(true)]
    fn clone(&self) -> Self {
        jbotci_tree::with_tree_stack(|| match self {
            Self::Leaf { text, range, role } => Self::Leaf {
                text: text.clone(),
                range: *range,
                role: *role,
            },
            Self::Node {
                children,
                range,
                constructs,
            } => Self::Node {
                children: children.clone(),
                range: *range,
                constructs: constructs.clone(),
            },
        })
    }
}

impl PartialEq for SExpr {
    #[requires(true)]
    #[ensures(true)]
    fn eq(&self, other: &Self) -> bool {
        jbotci_tree::with_tree_stack(|| match (self, other) {
            (
                Self::Leaf {
                    text: lt,
                    range: lr,
                    role: lrole,
                },
                Self::Leaf {
                    text: rt,
                    range: rr,
                    role: rrole,
                },
            ) => lt == rt && lr == rr && lrole == rrole,
            (
                Self::Node {
                    children: lc,
                    range: lr,
                    constructs: lcon,
                },
                Self::Node {
                    children: rc,
                    range: rr,
                    constructs: rcon,
                },
            ) => lr == rr && lcon == rcon && lc == rc,
            _ => false,
        })
    }
}

impl Eq for SExpr {}

impl std::fmt::Debug for SExpr {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        jbotci_tree::with_tree_stack(|| match self {
            Self::Leaf { text, range, role } => formatter
                .debug_struct("Leaf")
                .field("text", text)
                .field("range", range)
                .field("role", role)
                .finish(),
            Self::Node {
                children,
                range,
                constructs,
            } => formatter
                .debug_struct("Node")
                .field("children", children)
                .field("range", range)
                .field("constructs", constructs)
                .finish(),
        })
    }
}

#[requires(true)]
#[ensures(matches!(&ret, SExpr::Node { children, .. } if children.is_empty()))]
pub(crate) fn empty_node() -> SExpr {
    SExpr::Node {
        children: Vec::new(),
        range: None,
        constructs: Vec::new(),
    }
}

#[requires(true)]
#[ensures(matches!(&ret, SExpr::Node { children, .. } if children.iter().all(|child| !is_empty(child))))]
pub(crate) fn node(children: Vec<SExpr>) -> SExpr {
    node_with_constructs(children, Vec::new())
}

#[requires(true)]
#[ensures(matches!(&ret, SExpr::Node { children, .. } if children.iter().all(|child| !is_empty(child))))]
pub(crate) fn node_with_constructs(
    children: Vec<SExpr>,
    constructs: Vec<BracketSourceConstruct>,
) -> SExpr {
    let mut node_children = Vec::new();
    for child in children {
        match child {
            other if !is_empty(&other) => node_children.push(other),
            _ => {}
        }
    }
    let range = union_child_ranges(&node_children);
    SExpr::Node {
        children: node_children,
        range,
        constructs,
    }
}

#[cfg(test)]
#[requires(true)]
#[ensures(matches!(&ret, SExpr::Leaf { .. }) || is_empty(&ret))]
pub(crate) fn leaf(text: String) -> SExpr {
    leaf_with_range(text, None)
}

#[requires(range.is_none_or(|range| range.byte_start <= range.byte_end))]
#[ensures(matches!(&ret, SExpr::Leaf { .. }) || is_empty(&ret))]
pub(crate) fn leaf_with_range(text: String, range: Option<BracketSourceRange>) -> SExpr {
    leaf_with_range_and_role(text, range, LeafRole::Normal)
}

#[requires(range.is_none_or(|range| range.byte_start <= range.byte_end))]
#[ensures(matches!(&ret, SExpr::Leaf { .. }) || is_empty(&ret))]
pub(crate) fn elided_leaf_with_range(text: String, range: Option<BracketSourceRange>) -> SExpr {
    leaf_with_range_and_role(text, range, LeafRole::Elided)
}

#[requires(range.is_none_or(|range| range.byte_start <= range.byte_end))]
#[ensures(matches!(&ret, SExpr::Leaf { role: LeafRole::Error, .. }))]
pub(crate) fn error_leaf_with_range(text: String, range: Option<BracketSourceRange>) -> SExpr {
    SExpr::Leaf {
        text,
        range,
        role: LeafRole::Error,
    }
}

#[requires(range.is_none_or(|range| range.byte_start <= range.byte_end))]
#[ensures(matches!(&ret, SExpr::Leaf { .. }) || is_empty(&ret))]
fn leaf_with_range_and_role(
    text: String,
    range: Option<BracketSourceRange>,
    role: LeafRole,
) -> SExpr {
    if text.is_empty() {
        empty_node()
    } else {
        SExpr::Leaf { text, range, role }
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn is_empty(expr: &SExpr) -> bool {
    match expr {
        SExpr::Leaf { text, role, .. } => *role != LeafRole::Error && text.is_empty(),
        SExpr::Node { children, .. } => children.is_empty(),
    }
}

#[invariant(true)]
struct FlattenFrame {
    remaining: Vec<SExpr>,
    range: Option<BracketSourceRange>,
    constructs: Vec<BracketSourceConstruct>,
    flattened: Vec<SExpr>,
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn flatten(expr: SExpr) -> SExpr {
    let mut frames = Vec::new();
    let mut next = Some(expr);
    let mut completed = None;
    loop {
        if let Some(mut expr) = next.take() {
            match &mut expr {
                SExpr::Leaf { text, range, role } => {
                    completed = Some(SExpr::Leaf {
                        text: std::mem::take(text),
                        range: *range,
                        role: *role,
                    });
                }
                SExpr::Node {
                    children,
                    range,
                    constructs,
                } => {
                    let mut children = std::mem::take(children);
                    children.reverse();
                    frames.push(FlattenFrame {
                        remaining: children,
                        range: *range,
                        constructs: std::mem::take(constructs),
                        flattened: Vec::new(),
                    });
                    continue;
                }
            }
        }

        if let Some(value) = completed.take() {
            if let Some(mut parent) = frames.pop() {
                if !is_empty(&value) {
                    parent.flattened.push(value);
                }
                frames.push(parent);
            } else {
                return value;
            }
        }

        let Some(mut frame) = frames.pop() else {
            panic!("S-expression flatten traversal lost its root frame");
        };
        if let Some(child) = frame.remaining.pop() {
            frames.push(frame);
            next = Some(child);
            continue;
        }

        let FlattenFrame {
            remaining: _,
            range,
            constructs,
            flattened,
        } = frame;
        let mut flattened = flattened;
        completed = Some(if flattened.len() == 1 {
            attach_constructs(flattened.remove(0), constructs)
        } else {
            SExpr::Node {
                children: flattened,
                range,
                constructs,
            }
        });
    }
}

#[requires(true)]
#[ensures(true)]
fn attach_constructs(mut expr: SExpr, inherited: Vec<BracketSourceConstruct>) -> SExpr {
    let SExpr::Node { constructs, .. } = &mut expr else {
        return expr;
    };
    for construct in inherited {
        if !constructs.contains(&construct) {
            constructs.push(construct);
        }
    }
    expr
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
#[expensive_ensures(ret.as_ref().is_ok_and(|text| {
    text == &text_document(expr, layout, options).serialize(options.color)
}) || ret.is_err())]
pub(crate) fn render_text_with_limit(
    expr: &SExpr,
    layout: TextLayout,
    options: BracketRenderOptions,
    limit: ByteLimit,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<String, crate::OutputError> {
    cancellation
        .check()
        .map_err(|_| crate::OutputError::Interrupted)?;
    let document =
        build_document(expr, layout, options, cancellation, Some(limit)).map_err(|error| {
            if error.kind() == std::io::ErrorKind::Interrupted {
                crate::OutputError::Interrupted
            } else {
                crate::OutputError::from_render_io(error, limit)
            }
        })?;
    write_document(&document, options.color, limit, cancellation)
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
fn write_document(
    document: &styled::StyledText,
    color: bool,
    limit: ByteLimit,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<String, crate::OutputError> {
    document
        .write_limited(color, limit, cancellation)
        .map_err(|error| crate::OutputError::from_render_io(error, limit))
}

/// The next child that renders at least one byte.
///
/// Empty children stay in the cursor. Cancellation is read on every child.
#[requires(true)]
#[ensures(true)]
fn next_nonempty<'a>(
    children: &mut std::slice::Iter<'a, SExpr>,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> std::io::Result<Option<&'a SExpr>> {
    for child in children {
        note_sibling_scan();
        if cancellation.is_cancelled() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                jbotci_interrupt::Interrupted,
            ));
        }
        if has_text(child, cancellation)? {
            return Ok(Some(child));
        }
    }
    Ok(None)
}

/// Whether the expression renders at least one byte.
///
/// One cursor per open group. The scan stops at the first visible leaf.
#[requires(true)]
#[ensures(true)]
fn has_text(
    expr: &SExpr,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> std::io::Result<bool> {
    let mut nodes = vec![expr];
    let mut groups: Vec<ChildCursor<'_>> = Vec::new();
    while let Some(expr) = nodes.pop() {
        if cancellation.is_cancelled() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                jbotci_interrupt::Interrupted,
            ));
        }
        match expr {
            SExpr::Leaf { text, role, .. } => {
                if !text.is_empty() || *role == LeafRole::Error {
                    return Ok(true);
                }
            }
            SExpr::Node { children, .. } => groups.push(ChildCursor {
                rest: children.iter(),
            }),
        }
        while nodes.is_empty() {
            let Some(group) = groups.last_mut() else {
                break;
            };
            let Some(child) = group.rest.next() else {
                groups.pop();
                continue;
            };
            note_sibling_scan();
            if cancellation.is_cancelled() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    jbotci_interrupt::Interrupted,
                ));
            }
            nodes.push(child);
            break;
        }
    }
    Ok(false)
}

/// One unread tail of a bracket group.
///
/// The writer advances the tail after it emits a child.
#[invariant(true)]
struct ChildCursor<'a> {
    rest: std::slice::Iter<'a, SExpr>,
}

#[cfg(test)]
thread_local! {
    static SIBLING_SCANS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Children examined by the bracket writer since the last read.
#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn take_sibling_scans() -> u64 {
    SIBLING_SCANS.with(|count| count.replace(0))
}

#[requires(true)]
#[ensures(true)]
fn note_sibling_scan() {
    #[cfg(test)]
    SIBLING_SCANS.with(|count| count.set(count.get().saturating_add(1)));
}

#[invariant(true)]
#[invariant(::Node { .. } => true)]
#[invariant(::Close { .. } => true)]
#[invariant(::Siblings { .. } => true)]
enum BracketWriteStep<'a> {
    Node {
        depth: usize,
        expr: &'a SExpr,
    },
    Close {
        depth: usize,
    },
    /// The open bracket (if any) is already written. The cursor is the unread tail.
    Siblings {
        depth: usize,
        rest: std::slice::Iter<'a, SExpr>,
    },
}

#[requires(true)]
#[ensures(true)]
fn starts_with_line_break(
    mut expr: &SExpr,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> std::io::Result<bool> {
    loop {
        match expr {
            SExpr::Leaf {
                role: LeafRole::Error,
                ..
            } => return Ok(false),
            SExpr::Leaf { text, .. } => {
                return Ok(text.starts_with('\n') || text.starts_with('\r'));
            }
            SExpr::Node { children, .. } => {
                let mut iter = children.iter();
                let Some(first) = next_nonempty(&mut iter, cancellation)? else {
                    return Ok(false);
                };
                expr = first;
            }
        }
    }
}

/// A bracketed node emits its bracket before the first child.
///
/// The node starts with a line break only for one text child. That child is
/// checked with the same rule. Plain rendering keeps [`starts_with_line_break`].
#[requires(true)]
#[ensures(true)]
fn bracketed_starts_with_line_break(
    mut expr: &SExpr,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> std::io::Result<bool> {
    loop {
        match expr {
            SExpr::Node { children, .. } => {
                let mut iter = children.iter();
                let Some(only) = next_nonempty(&mut iter, cancellation)? else {
                    return Ok(false);
                };
                if next_nonempty(&mut iter, cancellation)?.is_some() {
                    return Ok(false);
                }
                expr = only;
            }
            other => return starts_with_line_break(other, cancellation),
        }
    }
}

#[requires(true)]
#[ensures(ret.italic == (role == LeafRole::Elided))]
#[ensures(ret.strikethrough == (role == LeafRole::Error))]
fn leaf_style(depth: usize, role: LeafRole) -> TextStyle {
    new!(TextStyle {
        color: Some(if role == LeafRole::Error {
            "\x1b[91m"
        } else {
            styled::ansi_color_for_depth(depth)
        }),
        italic: role == LeafRole::Elided,
        strikethrough: role == LeafRole::Error,
    })
}

#[requires(true)]
#[ensures(ret.is_ok() || cancellation.is_cancelled())]
#[ensures(ret.as_ref().err().is_none_or(|error| error.kind() == std::io::ErrorKind::Interrupted))]
fn check_cancellation(cancellation: &jbotci_interrupt::CancellationToken) -> std::io::Result<()> {
    if cancellation.is_cancelled() {
        Err(std::io::Error::new(
            std::io::ErrorKind::Interrupted,
            jbotci_interrupt::Interrupted,
        ))
    } else {
        Ok(())
    }
}

#[requires(true)]
#[ensures(!ret.lines.is_empty())]
fn text_document(expr: &SExpr, layout: TextLayout, options: BracketRenderOptions) -> StyledText {
    build_document(
        expr,
        layout,
        options,
        &jbotci_interrupt::CancellationToken::never(),
        None,
    )
    .expect("text document build does not cancel")
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| !text.lines.is_empty()) || ret.is_err())]
fn build_document(
    expr: &SExpr,
    layout: TextLayout,
    options: BracketRenderOptions,
    cancellation: &jbotci_interrupt::CancellationToken,
    budget: Option<ByteLimit>,
) -> std::io::Result<StyledText> {
    let mut builder = StyledBuilder::new();
    if let Some(limit) = budget {
        builder.set_byte_budget(limit.get(), options.color);
    }
    append_expr(&mut builder, 0, expr, layout, options, cancellation)?;
    builder.try_finish()
}

#[cfg(test)]
#[requires(true)]
#[ensures(!ret.lines.is_empty())]
fn bracket_document_at_depth(
    depth: usize,
    expr: &SExpr,
    options: BracketRenderOptions,
) -> StyledText {
    let mut builder = StyledBuilder::new();
    append_expr(
        &mut builder,
        depth,
        expr,
        TextLayout::Groups,
        options,
        &jbotci_interrupt::CancellationToken::never(),
    )
    .expect("bracket document build does not cancel");
    builder.finish()
}

#[requires(true)]
#[ensures(true)]
fn append_expr(
    builder: &mut StyledBuilder,
    depth: usize,
    expr: &SExpr,
    layout: TextLayout,
    options: BracketRenderOptions,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> std::io::Result<()> {
    // One native frame per nesting level overflows the default thread on a
    // deep `lo nu` chain. The pending steps sit on a heap stack.
    let mut steps = vec![BracketWriteStep::Node { depth, expr }];
    while let Some(step) = steps.pop() {
        match step {
            BracketWriteStep::Siblings { depth, mut rest } => {
                let Some(next) = next_nonempty(&mut rest, cancellation)? else {
                    continue;
                };
                let starts_with_break = match layout {
                    TextLayout::Groups => bracketed_starts_with_line_break(next, cancellation)?,
                    TextLayout::Plain => starts_with_line_break(next, cancellation)?,
                };
                builder.push_separator(starts_with_break);
                builder.check_budget()?;
                steps.push(BracketWriteStep::Siblings { depth, rest });
                steps.push(BracketWriteStep::Node {
                    depth: depth + 1,
                    expr: next,
                });
            }
            BracketWriteStep::Close { depth } => {
                let (_, close) = bracket_pair(depth, options.insert_hair_space);
                builder.push_text(close, TextStyle::for_depth(depth));
                builder.check_budget()?;
            }
            BracketWriteStep::Node { depth, expr } => {
                check_cancellation(cancellation)?;
                builder.check_budget()?;
                match expr {
                    SExpr::Leaf { text, role, .. } => {
                        if text.is_empty() && *role != LeafRole::Error {
                            continue;
                        }
                        append_leaf(builder, depth, text, *role)?;
                    }
                    SExpr::Node { children, .. } => {
                        // One cursor for this group. The first two visible
                        // children decide whether the group needs brackets.
                        // Later children stay unread until this child is emitted.
                        let mut rest = children.iter();
                        let Some(first) = next_nonempty(&mut rest, cancellation)? else {
                            continue;
                        };
                        let mut probe = rest.clone();
                        if next_nonempty(&mut probe, cancellation)?.is_none() {
                            steps.push(BracketWriteStep::Node {
                                depth: depth + 1,
                                expr: first,
                            });
                            continue;
                        }
                        if layout == TextLayout::Groups {
                            let (open, _) = bracket_pair(depth, options.insert_hair_space);
                            builder.push_text(open, TextStyle::for_depth(depth));
                            builder.check_budget()?;
                            steps.push(BracketWriteStep::Close { depth });
                        }
                        steps.push(BracketWriteStep::Siblings { depth, rest });
                        steps.push(BracketWriteStep::Node {
                            depth: depth + 1,
                            expr: first,
                        });
                    }
                }
            }
        }
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn append_leaf(
    builder: &mut StyledBuilder,
    depth: usize,
    text: &str,
    role: LeafRole,
) -> std::io::Result<()> {
    let style = leaf_style(depth, role);
    if role == LeafRole::Error {
        let marker = TextStyle::error_marker();
        builder.push_text("‼", marker);
        builder.push_text(text, style);
        builder.push_text("‼", marker);
    } else {
        builder.push_text(text, style);
    }
    builder.check_budget()
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn render_bracketed_with_options(expr: &SExpr, options: BracketRenderOptions) -> String {
    render_text_with_limit(
        expr,
        TextLayout::Groups,
        options,
        ByteLimit::new(usize::MAX).expect("positive limit"),
        &jbotci_interrupt::CancellationToken::never(),
    )
    .expect("unrestricted bracket rendering")
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn render_source_fragments_with_options(
    expr: &SExpr,
    layout: TextLayout,
    options: BracketRenderOptions,
) -> Vec<BracketSourceFragment> {
    render_source_fragments_at_depth(0, expr, layout, options)
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn render_bracketed_at_depth(depth: usize, expr: &SExpr, options: BracketRenderOptions) -> String {
    bracket_document_at_depth(depth, expr, options).serialize(options.color)
}

#[requires(true)]
#[ensures(true)]
fn render_source_fragments_at_depth(
    depth: usize,
    expr: &SExpr,
    layout: TextLayout,
    options: BracketRenderOptions,
) -> Vec<BracketSourceFragment> {
    // One native frame per nesting level overflows the default thread on a
    // deep `lo nu` chain. Child results sit on a heap stack.
    let mut jobs = vec![FragmentJob::Enter { depth, expr }];
    let mut results: Vec<Vec<BracketSourceFragment>> = Vec::new();
    while let Some(job) = jobs.pop() {
        match job {
            FragmentJob::Enter { depth, expr } => match expr {
                SExpr::Leaf { text, range, role } => {
                    results.push(vec![BracketSourceFragment::Text {
                        text: if *role == LeafRole::Error {
                            format!("‼{text}‼")
                        } else {
                            text.clone()
                        },
                        range: *range,
                        role: match role {
                            LeafRole::Normal => BracketSourceFragmentRole::Normal,
                            LeafRole::Elided => BracketSourceFragmentRole::Elided,
                            LeafRole::Error => BracketSourceFragmentRole::Error,
                        },
                    }]);
                }
                SExpr::Node { children, .. } => {
                    jobs.push(FragmentJob::Finish {
                        depth,
                        expr,
                        child_count: children.len(),
                    });
                    for child in children.iter().rev() {
                        jobs.push(FragmentJob::Enter {
                            depth: depth + 1,
                            expr: child,
                        });
                    }
                }
            },
            FragmentJob::Finish {
                depth,
                expr,
                child_count,
            } => {
                let start = results.len() - child_count;
                let mut rendered = Vec::new();
                for child_fragments in results.drain(start..) {
                    rendered.extend(
                        child_fragments
                            .into_iter()
                            .filter(|fragment| !source_fragment_is_empty(fragment)),
                    );
                }
                let SExpr::Node {
                    range, constructs, ..
                } = expr
                else {
                    unreachable!("fragment finish runs on a node");
                };
                results.push(match rendered.as_slice() {
                    [] => Vec::new(),
                    [single] => vec![single.clone()],
                    _ => {
                        let brackets = layout == TextLayout::Groups;
                        let (open, close) = if brackets {
                            bracket_pair(depth, options.insert_hair_space)
                        } else {
                            ("", "")
                        };
                        let mut children = Vec::new();
                        if brackets {
                            children.push(BracketSourceFragment::Text {
                                text: open.to_owned(),
                                range: *range,
                                role: BracketSourceFragmentRole::Normal,
                            });
                        }
                        for (index, fragment) in rendered.into_iter().enumerate() {
                            if index > 0 {
                                children.push(BracketSourceFragment::Text {
                                    text: " ".to_owned(),
                                    range: None,
                                    role: BracketSourceFragmentRole::Normal,
                                });
                            }
                            children.push(fragment);
                        }
                        if brackets {
                            children.push(BracketSourceFragment::Text {
                                text: close.to_owned(),
                                range: *range,
                                role: BracketSourceFragmentRole::Normal,
                            });
                        }
                        vec![BracketSourceFragment::Span {
                            range: *range,
                            constructs: constructs.clone(),
                            children,
                        }]
                    }
                });
            }
        }
    }
    results
        .pop()
        .expect("fragment render keeps its root result")
}

#[invariant(true)]
#[invariant(::Enter { .. } => true)]
#[invariant(::Finish { .. } => true)]
enum FragmentJob<'a> {
    Enter {
        depth: usize,
        expr: &'a SExpr,
    },
    Finish {
        depth: usize,
        expr: &'a SExpr,
        child_count: usize,
    },
}

#[requires(true)]
#[ensures(true)]
fn source_fragment_is_empty(fragment: &BracketSourceFragment) -> bool {
    match fragment {
        BracketSourceFragment::Text { text, .. } => text.is_empty(),
        BracketSourceFragment::Span { children, .. } => children.is_empty(),
    }
}

#[requires(true)]
#[ensures(ret.is_none_or(|range| range.byte_start <= range.byte_end))]
fn union_child_ranges(children: &[SExpr]) -> Option<BracketSourceRange> {
    let mut ranges = children.iter().filter_map(expr_range);
    let range = ranges.next()?;
    let mut byte_start = range.byte_start;
    let mut byte_end = range.byte_end;
    for child_range in ranges {
        byte_start = byte_start.min(child_range.byte_start);
        byte_end = byte_end.max(child_range.byte_end);
    }
    Some(new!(BracketSourceRange {
        byte_start,
        byte_end,
    }))
}

#[requires(true)]
#[ensures(ret.is_none_or(|range| range.byte_start <= range.byte_end))]
pub(crate) fn expr_range(expr: &SExpr) -> Option<BracketSourceRange> {
    match expr {
        SExpr::Leaf { range, .. } | SExpr::Node { range, .. } => *range,
    }
}

#[requires(true)]
#[ensures(!ret.0.is_empty() && !ret.1.is_empty())]
fn bracket_pair(depth: usize, insert_hair_space: bool) -> (&'static str, &'static str) {
    match (depth % 3, insert_hair_space) {
        (0, false) => ("(", ")"),
        (1, false) => ("[", "]"),
        (_, false) => ("{", "}"),
        (0, true) => ("(\u{200a}", "\u{200a})"),
        (1, true) => ("[\u{200a}", "\u{200a}]"),
        (_, true) => ("{\u{200a}", "\u{200a}}"),
    }
}

#[cfg(test)]
#[requires(true)]
#[ensures(!options.color && role != LeafRole::Error -> ret == old(text.clone()))]
#[ensures(!options.color && role == LeafRole::Error -> ret.starts_with('‼') && ret.ends_with('‼'))]
#[ensures(options.color && role != LeafRole::Error && old(!text.is_empty()) && old(text.chars().any(|character| !character.is_whitespace())) && old(!text.starts_with('\n') && !text.starts_with('\r')) -> ret.starts_with(styled::ansi_color_for_depth(depth)))]
#[ensures(options.color && role == LeafRole::Error && old(!text.starts_with('\n') && !text.starts_with('\r')) -> ret.starts_with("\x1b[91m‼"))]
fn style_at_depth(
    depth: usize,
    text: String,
    options: BracketRenderOptions,
    role: LeafRole,
) -> String {
    render_bracketed_at_depth(
        depth,
        &SExpr::Leaf {
            text,
            range: None,
            role,
        },
        options,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[allow(unused_imports)]
    use bityzba::{ensures, requires};

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn flatten_collapses_deeply_nested_single_child_groups() {
        let expr = node(vec![node(vec![node(vec![leaf(String::from("foo"))])])]);

        let flattened = flatten(expr);

        assert_eq!(flattened, leaf(String::from("foo")));
        assert_eq!(
            render_bracketed_with_options(&flattened, BracketRenderOptions::default()),
            "foo"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_multi_child_node_keeps_the_space_before_its_bracket() {
        let expr = node(vec![
            leaf("a".to_owned()),
            node(vec![leaf("\nb".to_owned()), leaf("c".to_owned())]),
        ]);
        assert_eq!(
            render_bracketed_with_options(&expr, BracketRenderOptions::default()),
            "(a [\nb c])"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_single_child_break_still_starts_the_parent() {
        let expr = node(vec![
            leaf("a".to_owned()),
            node(vec![leaf("\nb".to_owned())]),
        ]);
        assert_eq!(
            render_bracketed_with_options(&expr, BracketRenderOptions::default()),
            "(a\nb)"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn render_collapses_single_non_empty_child_after_filtering_empty_children() {
        let expr = node(vec![empty_node(), leaf(String::from("foo")), empty_node()]);

        assert_eq!(
            render_bracketed_with_options(&expr, BracketRenderOptions::default()),
            "foo"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn wide_row_stops_at_one_byte_after_the_first_leaf() {
        let _ = take_sibling_scans();
        let expr = node(
            (0..1_000_000)
                .map(|_| leaf(String::from("a")))
                .collect::<Vec<_>>(),
        );
        let options = BracketRenderOptions {
            color: false,
            insert_hair_space: false,
            ..BracketRenderOptions::default()
        };
        let result = render_text_with_limit(
            &expr,
            TextLayout::Groups,
            options,
            ByteLimit::new(1).expect("positive limit"),
            &jbotci_interrupt::CancellationToken::never(),
        );
        assert!(matches!(result, Err(crate::OutputError::Limit { .. })));
        assert_eq!(take_sibling_scans(), 2);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn deep_single_child_row_still_renders_the_leaf() {
        let mut expr = leaf(String::from("foo"));
        for _ in 0..64 {
            expr = node(vec![expr]);
        }
        assert_eq!(
            render_bracketed_with_options(
                &expr,
                BracketRenderOptions {
                    color: false,
                    insert_hair_space: false,
                    ..BracketRenderOptions::default()
                },
            ),
            "foo"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn wide_empty_prefix_stops_when_the_flag_trips() {
        let _ = take_sibling_scans();
        let mut children = Vec::new();
        for _ in 0..1_000 {
            children.push(empty_node());
        }
        children.push(leaf(String::from("a")));
        let expr = SExpr::Node {
            children,
            range: None,
            constructs: Vec::new(),
        };
        let result = render_text_with_limit(
            &expr,
            TextLayout::Groups,
            BracketRenderOptions {
                color: false,
                insert_hair_space: false,
                ..BracketRenderOptions::default()
            },
            ByteLimit::new(usize::MAX).expect("positive limit"),
            &jbotci_interrupt::CancellationToken::trip_after_checks(5),
        );
        assert!(matches!(result, Err(crate::OutputError::Interrupted)));
        let scans = take_sibling_scans();
        assert!(scans > 0, "the scan reads the cancellation flag");
        assert!(
            scans < 64,
            "a tripped flag stops the sibling cursor, scans {scans}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn color_cycle_uses_bright_blue_and_bright_cyan() {
        let expected = [
            "\x1b[35m", "\x1b[94m", "\x1b[32m", "\x1b[31m", "\x1b[33m", "\x1b[96m",
        ];

        for (depth, color) in expected.iter().enumerate() {
            assert_eq!(styled::ansi_color_for_depth(depth), *color);
            assert_eq!(styled::ansi_color_for_depth(depth + expected.len()), *color);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn colored_multiline_leaves_reset_each_line_in_brackets_and_plain() {
        let options = BracketRenderOptions {
            color: true,
            ..BracketRenderOptions::default()
        };
        for (text, expected) in [
            ("hello\nworld", "\x1b[35mhello\x1b[0m\n\x1b[35mworld\x1b[0m"),
            (
                "hello\r\nworld",
                "\x1b[35mhello\x1b[0m\r\n\x1b[35mworld\x1b[0m",
            ),
            (
                "hello\n\nworld",
                "\x1b[35mhello\x1b[0m\n\n\x1b[35mworld\x1b[0m",
            ),
        ] {
            let expr = SExpr::Leaf {
                text: text.to_owned(),
                range: None,
                role: LeafRole::Normal,
            };
            let bracketed = render_text_with_limit(
                &expr,
                TextLayout::Groups,
                options,
                ByteLimit::new(usize::MAX).expect("positive limit"),
                &jbotci_interrupt::CancellationToken::never(),
            )
            .expect("colored brackets");
            let plain = render_text_with_limit(
                &expr,
                TextLayout::Plain,
                options,
                ByteLimit::new(usize::MAX).expect("positive limit"),
                &jbotci_interrupt::CancellationToken::never(),
            )
            .expect("colored plain");
            assert_eq!(bracketed, expected, "{text:?}");
            assert_eq!(plain, expected, "{text:?}");
            assert!(
                plain
                    .lines()
                    .all(|line| line.is_empty() || line.ends_with("\x1b[0m")),
                "{plain:?}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn colored_trailing_line_breaks_leave_blank_lines_bare() {
        let options = BracketRenderOptions {
            color: true,
            ..BracketRenderOptions::default()
        };
        let expr = SExpr::Leaf {
            text: "hello\n\n".to_owned(),
            range: None,
            role: LeafRole::Normal,
        };
        let expected = "\x1b[35mhello\x1b[0m\n\n";
        let bracketed = render_text_with_limit(
            &expr,
            TextLayout::Groups,
            options,
            ByteLimit::new(usize::MAX).expect("positive limit"),
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("colored trailing brackets");
        let plain = render_text_with_limit(
            &expr,
            TextLayout::Plain,
            options,
            ByteLimit::new(usize::MAX).expect("positive limit"),
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("colored trailing plain");
        assert_eq!(bracketed, expected);
        assert_eq!(plain, expected);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn colored_leading_line_break_resets_and_reopens_the_parent_and_leaf() {
        let options = BracketRenderOptions {
            color: true,
            ..BracketRenderOptions::default()
        };
        let expr = node(vec![leaf("a".to_owned()), leaf("\nb".to_owned())]);
        let bracketed = render_text_with_limit(
            &expr,
            TextLayout::Groups,
            options,
            ByteLimit::new(usize::MAX).expect("positive limit"),
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("colored leading brackets");
        let plain = render_text_with_limit(
            &expr,
            TextLayout::Plain,
            options,
            ByteLimit::new(usize::MAX).expect("positive limit"),
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("colored leading plain");
        assert_eq!(
            bracketed,
            "\x1b[35m(\x1b[94ma\x1b[0m\n\x1b[94mb\x1b[35m)\x1b[0m"
        );
        assert_eq!(plain, "\x1b[94ma\x1b[0m\n\x1b[94mb\x1b[0m");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn colored_multiline_error_leaves_mark_only_the_outer_bounds() {
        let options = BracketRenderOptions {
            color: true,
            ..BracketRenderOptions::default()
        };
        let expr = SExpr::Leaf {
            text: "hello\nworld".to_owned(),
            range: None,
            role: LeafRole::Error,
        };
        let expected = "\x1b[91m‼\x1b[9mhello\x1b[0m\n\x1b[91m\x1b[9mworld\x1b[29m‼\x1b[0m";
        let bracketed = render_text_with_limit(
            &expr,
            TextLayout::Groups,
            options,
            ByteLimit::new(usize::MAX).expect("positive limit"),
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("colored error brackets");
        let plain = render_text_with_limit(
            &expr,
            TextLayout::Plain,
            options,
            ByteLimit::new(usize::MAX).expect("positive limit"),
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("colored error plain");
        assert_eq!(bracketed, expected);
        assert_eq!(plain, expected);
        assert_eq!(plain.matches('‼').count(), 2, "{plain:?}");
        assert!(plain.starts_with("\x1b[91m‼\x1b[9m"), "{plain:?}");
        assert!(plain.ends_with("\x1b[29m‼\x1b[0m"), "{plain:?}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn colorized_text_restores_updated_parent_depth_color() {
        let options = BracketRenderOptions {
            color: true,
            ..BracketRenderOptions::default()
        };

        assert_eq!(
            style_at_depth(0, String::from("foo"), options, LeafRole::Normal),
            "\x1b[35mfoo\x1b[0m"
        );
        assert_eq!(
            style_at_depth(2, String::from("foo"), options, LeafRole::Normal),
            "\x1b[32mfoo\x1b[0m"
        );
        assert_eq!(
            style_at_depth(6, String::from("foo"), options, LeafRole::Normal),
            "\x1b[35mfoo\x1b[0m"
        );
        assert_eq!(
            style_at_depth(1, String::from("foo"), options, LeafRole::Elided),
            "\x1b[94m\x1b[3mfoo\x1b[0m"
        );
        assert_eq!(
            style_at_depth(2, String::from("ku"), options, LeafRole::Error),
            "\x1b[91m‼\x1b[9mku\x1b[29m‼\x1b[0m"
        );
        assert_eq!(
            style_at_depth(2, String::new(), options, LeafRole::Error),
            "\x1b[91m‼‼\x1b[0m"
        );

        let grouped = node(vec![
            SExpr::Leaf {
                text: String::from("foo"),
                range: None,
                role: LeafRole::Elided,
            },
            leaf(String::from("bar")),
        ]);
        assert_eq!(
            render_bracketed_at_depth(0, &grouped, options),
            "\x1b[35m(\x1b[94m\x1b[3mfoo\x1b[0m \x1b[94mbar\x1b[35m)\x1b[0m"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn deep_sexpr_and_bracket_fragments_survive_2_mib_stack() {
        let handle = std::thread::Builder::new()
            .stack_size(2 * 1024 * 1024)
            .spawn(|| {
                let mut expr = leaf(String::from("mi"));
                for _ in 0..20_000 {
                    expr = node(vec![expr, leaf(String::from("ui"))]);
                }
                let cloned = expr.clone();
                assert_eq!(expr, cloned);
                let debug_text = format!("{expr:?}");
                assert!(debug_text.starts_with("Node {"));

                let flattened = flatten(cloned);
                let rendered =
                    render_bracketed_with_options(&flattened, BracketRenderOptions::default());
                assert!(rendered.contains("mi"));
                let fragments = render_source_fragments_with_options(
                    &flattened,
                    TextLayout::Groups,
                    BracketRenderOptions::default(),
                );
                let cloned_fragments = fragments.clone();
                assert_eq!(fragments, cloned_fragments);
                let frag_debug = format!("{fragments:?}");
                assert!(!frag_debug.is_empty());
                drop(cloned_fragments);
                drop(fragments);
                drop(flattened);
                drop(expr);
            })
            .expect("spawn 2 MiB thread");
        handle
            .join()
            .expect("2 MiB thread completed deep SExpr/BracketSourceFragment test");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn colored_whitespace_lines_breaks_and_separators_stay_unstyled() {
        let options = BracketRenderOptions {
            color: true,
            ..BracketRenderOptions::default()
        };
        let cases = [
            (
                "hello\n   \nworld",
                "\x1b[35mhello\x1b[0m\n   \n\x1b[35mworld\x1b[0m",
            ),
            (
                "hello\n\t\nworld",
                "\x1b[35mhello\x1b[0m\n\t\n\x1b[35mworld\x1b[0m",
            ),
            ("hello\rworld", "\x1b[35mhello\x1b[0m\r\x1b[35mworld\x1b[0m"),
            (
                "hello\n\r\r\nworld",
                "\x1b[35mhello\x1b[0m\n\r\r\n\x1b[35mworld\x1b[0m",
            ),
        ];
        for (text, expected) in cases {
            let expr = SExpr::Leaf {
                text: text.to_owned(),
                range: None,
                role: LeafRole::Normal,
            };
            assert_eq!(
                super::render_colored(&expr, options, false),
                expected,
                "{text:?}"
            );
            assert_eq!(
                super::render_colored(&expr, options, true),
                expected,
                "{text:?}"
            );
            super::assert_blank_lines_have_no_escapes(&expr, options);
        }

        let broken = node(vec![leaf("a\n".to_owned()), leaf("\nb".to_owned())]);
        assert_eq!(
            super::render_colored(&broken, options, false),
            "\x1b[35m(\x1b[94ma\x1b[0m\n\n\x1b[94mb\x1b[35m)\x1b[0m"
        );
        assert_eq!(
            super::render_colored(&broken, options, true),
            "\x1b[94ma\x1b[0m\n\n\x1b[94mb\x1b[0m"
        );
        super::assert_blank_lines_have_no_escapes(&broken, options);

        let error = SExpr::Leaf {
            text: "ku\n".to_owned(),
            range: None,
            role: LeafRole::Error,
        };
        let error_expected = "\x1b[91m‼\x1b[9mku\x1b[0m\n\x1b[91m‼\x1b[0m";
        assert_eq!(
            super::render_colored(&error, options, false),
            error_expected
        );
        assert_eq!(super::render_colored(&error, options, true), error_expected);
        assert!(!error_expected.contains("\x1b[9m\x1b[29m"));

        let spaced_error = SExpr::Leaf {
            text: "ku\n   \nku".to_owned(),
            range: None,
            role: LeafRole::Error,
        };
        let spaced_expected = "\x1b[91m‼\x1b[9mku\x1b[0m\n   \n\x1b[91m\x1b[9mku\x1b[29m‼\x1b[0m";
        assert_eq!(
            super::render_colored(&spaced_error, options, false),
            spaced_expected
        );
        assert_eq!(
            super::render_colored(&spaced_error, options, true),
            spaced_expected
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn colored_leaf_text_matches_the_styled_document_for_every_style() {
        let atoms = ["a", " ", "\t", "\n", "\r\n", "\r", "  ", "\t "];
        let mut texts = Vec::new();
        for first in atoms {
            texts.push(first.to_owned());
            for second in atoms {
                texts.push(format!("{first}{second}"));
                for third in atoms {
                    texts.push(format!("{first}{second}{third}"));
                }
            }
        }
        let options = BracketRenderOptions {
            color: true,
            ..BracketRenderOptions::default()
        };
        let roles = [LeafRole::Normal, LeafRole::Elided, LeafRole::Error];
        for text in &texts {
            for role in roles {
                for depth in 0..6 {
                    let expr = SExpr::Leaf {
                        text: text.clone(),
                        range: None,
                        role,
                    };
                    super::assert_document_round_trip(&expr, depth, options);
                }
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn the_byte_limit_matches_the_serialized_length() {
        let expr = SExpr::Leaf {
            text: "abc".to_owned(),
            range: None,
            role: LeafRole::Normal,
        };
        let cancel = jbotci_interrupt::CancellationToken::never();
        for color in [false, true] {
            for layout in [TextLayout::Groups, TextLayout::Plain] {
                let options = BracketRenderOptions {
                    color,
                    ..BracketRenderOptions::default()
                };
                let full = super::text_document(&expr, layout, options).serialize(color);
                assert!(full.len() > 1, "{full:?}");
                let fit = ByteLimit::new(full.len()).expect("positive limit");
                let short = ByteLimit::new(full.len() - 1).expect("positive limit");
                let rendered = super::render_text_with_limit(&expr, layout, options, fit, &cancel);
                assert_eq!(rendered.expect("exact limit"), full);
                let rejected =
                    super::render_text_with_limit(&expr, layout, options, short, &cancel);
                assert!(
                    matches!(rejected, Err(crate::OutputError::Limit { .. })),
                    "{rejected:?}"
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_megabyte_leaf_stops_at_32_bytes() {
        let expr = SExpr::Leaf {
            text: "a".repeat(1_000_000),
            range: None,
            role: LeafRole::Normal,
        };
        let cancel = jbotci_interrupt::CancellationToken::never();
        let limit = ByteLimit::new(32).expect("positive limit");
        for color in [false, true] {
            let options = BracketRenderOptions {
                color,
                ..BracketRenderOptions::default()
            };
            for layout in [TextLayout::Groups, TextLayout::Plain] {
                assert!(matches!(
                    super::render_text_with_limit(&expr, layout, options, limit, &cancel),
                    Err(crate::OutputError::Limit { .. })
                ));
            }
        }
    }
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn render_colored(expr: &SExpr, options: BracketRenderOptions, plain: bool) -> String {
    let limit = ByteLimit::new(usize::MAX).expect("positive limit");
    let cancellation = jbotci_interrupt::CancellationToken::never();
    let layout = if plain {
        TextLayout::Plain
    } else {
        TextLayout::Groups
    };
    render_text_with_limit(expr, layout, options, limit, &cancellation).expect("colored text")
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn assert_blank_lines_have_no_escapes(expr: &SExpr, options: BracketRenderOptions) {
    for layout in [TextLayout::Groups, TextLayout::Plain] {
        let rendered = render_colored(expr, options, layout == TextLayout::Plain);
        let document = text_document(expr, layout, options);
        assert_eq!(rendered, document.serialize(true));
        let mut rest = rendered.as_str();
        for line in &document.lines {
            let piece = if let Some(ending) = line.ending {
                let marker = match ending {
                    styled::LineBreak::Lf => "\n",
                    styled::LineBreak::CrLf => "\r\n",
                    styled::LineBreak::Cr => "\r",
                };
                let index = rest.find(marker).expect("line break");
                let piece = &rest[..index];
                rest = &rest[index + marker.len()..];
                piece
            } else {
                let piece = rest;
                rest = "";
                piece
            };
            let unstyled = line
                .segments
                .iter()
                .all(|segment| !segment.style.is_styled());
            if unstyled {
                assert!(!piece.contains('\u{1b}'), "{piece:?} in {rendered:?}");
            }
            if line
                .segments
                .last()
                .is_some_and(|segment| segment.style.is_styled())
            {
                assert!(piece.ends_with("\x1b[0m"), "{piece:?}");
            }
        }
        assert!(rest.is_empty(), "{rest:?}");
    }
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn assert_document_round_trip(expr: &SExpr, depth: usize, options: BracketRenderOptions) {
    let bracketed = render_bracketed_at_depth(depth, expr, options);
    let document = bracket_document_at_depth(depth, expr, options);
    assert_eq!(bracketed, document.serialize(true));
    let plain_options = options;
    let plain = render_colored(expr, plain_options, true);
    let plain_document = text_document(expr, TextLayout::Plain, plain_options);
    assert_eq!(plain, plain_document.serialize(true));
    assert_eq!(
        document.serialize(false).contains('\u{1b}'),
        false,
        "{expr:?}"
    );
    for line in document.lines.iter().chain(plain_document.lines.iter()) {
        let blank = line.segments.is_empty()
            || line
                .segments
                .iter()
                .all(|segment| segment.text.chars().all(char::is_whitespace));
        if blank {
            assert!(
                line.segments
                    .iter()
                    .all(|segment| !segment.style.is_styled()),
                "{line:?}"
            );
        }
    }
}
