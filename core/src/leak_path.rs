//! Rig only: after a collection, print the shortest chain of references from the roots to movie
//! clips that are off the stage and whose class name contains `RUFFLE_LEAKPATH`.

use crate::avm2::object::ScriptObjectWrapper;
use crate::display_object::{MovieClip, TDisplayObject};
use gc_arena::collect::Trace;
use gc_arena::{Collect, Gc, GcWeak};
use std::collections::{HashMap, VecDeque};

struct Finder<'gc> {
    queue: VecDeque<Gc<'gc, ()>>,
    /// Each pointer reached, with the pointer it was first reached from.
    seen: HashMap<usize, usize>,
    current: usize,
    found: Vec<Gc<'gc, ()>>,
    needle: String,
    class_needle: String,
    /// The containers being traced, outermost first, and what each pointer was found inside.
    inside: Vec<&'static str>,
    via: HashMap<usize, String>,
}

fn address(gc: Gc<'_, ()>) -> usize {
    Gc::as_ptr(gc) as usize
}

fn describe(gc: Gc<'_, ()>) -> String {
    let name = Gc::debug_name(gc);
    let short = name.split('<').next().unwrap_or(name);
    let short = short.rsplit("::").next().unwrap_or(short).to_string();
    if name.contains("movie_clip::MovieClipData") {
        // SAFETY: the pointer was allocated as this type.
        let clip = unsafe { clip_of(gc) };
        return format!(
            "{short} class={} name={} parent={}",
            class_of_clip(clip),
            clip.name().map(|n| n.to_string()).unwrap_or_default(),
            clip.parent().is_some()
        );
    }
    if name.contains("avm2::class::ClassData") {
        let class = unsafe { std::mem::transmute::<Gc<'_, ()>, crate::avm2::Class<'_>>(gc) };
        return format!("{short} {}", class.name().local_name());
    }
    if name.contains("::avm2::object::") && name.contains("ObjectData") && !name.contains("Mut") {
        // SAFETY: every AVM2 object's data starts with the script object's data.
        let object = ScriptObjectWrapper(unsafe { Gc::cast(gc) });
        return format!(
            "{short} class={}",
            object.instance_class().name().local_name()
        );
    }
    short
}

unsafe fn clip_of<'gc>(gc: Gc<'gc, ()>) -> MovieClip<'gc> {
    unsafe { std::mem::transmute::<Gc<'gc, ()>, MovieClip<'gc>>(gc) }
}

fn class_of_clip(clip: MovieClip<'_>) -> String {
    clip.object2()
        .map(|o| {
            use crate::avm2::object::TObject;
            o.instance_class().name().local_name().to_string()
        })
        .unwrap_or_default()
}

impl<'gc> Trace<'gc> for Finder<'gc> {
    fn trace_gc(&mut self, gc: Gc<'gc, ()>) {
        let at = address(gc);
        if self.seen.contains_key(&at) {
            return;
        }
        self.seen.insert(at, self.current);
        if !self.inside.is_empty() {
            let short: Vec<&str> = self.inside.iter().map(|n| { let n = n.split('<').next().unwrap_or(n); n.rsplit("::").next().unwrap_or(n) }).collect();
            self.via.insert(at, short.join("/"));
        }
        if Gc::debug_name(gc).contains("movie_clip::MovieClipData") {
            let clip = unsafe { clip_of(gc) };
            let mut top = clip;
            while let Some(parent) = top.parent().and_then(|p| p.as_movie_clip()) {
                top = parent;
            }
            if top.parent().is_none() && class_of_clip(clip).contains(&self.needle) {
                self.found.push(gc);
            }
        }
        if !self.class_needle.is_empty() && Gc::debug_name(gc).contains("avm2::class::ClassData") {
            // SAFETY: the pointer was allocated as this type.
            let class = unsafe { std::mem::transmute::<Gc<'gc, ()>, crate::avm2::Class<'gc>>(gc) };
            if class.name().local_name().to_string() == self.class_needle {
                self.found.push(gc);
            }
        }
        self.queue.push_back(gc);
    }

    fn trace_gc_weak(&mut self, _gc: GcWeak<'gc, ()>) {}

    fn debug_enter(&mut self, name: &'static str) {
        self.inside.push(name);
    }

    fn debug_exit(&mut self) {
        self.inside.pop();
    }
}

pub fn report<'gc, R: Collect<'gc>>(root: &R) {
    let Ok(needle) = std::env::var("RUFFLE_LEAKPATH") else {
        return;
    };
    let mut finder = Finder {
        queue: VecDeque::new(),
        seen: HashMap::new(),
        current: 0,
        found: Vec::new(),
        needle,
        class_needle: std::env::var("RUFFLE_LEAKCLASS").unwrap_or_default(),
        inside: Vec::new(),
        via: HashMap::new(),
    };
    root.trace(&mut finder);
    let mut by_address = HashMap::new();
    while let Some(gc) = finder.queue.pop_front() {
        by_address.insert(address(gc), gc);
        finder.current = address(gc);
        Gc::debug_trace(gc, &mut finder);
    }
    tracing::info!(target: "avm_trace", "LEAKPATH {} reachable, {} off-stage matches", finder.seen.len(), finder.found.len());
    // How many objects of each type are reachable, and the off-stage clips by class.
    let mut types: HashMap<&'static str, usize> = HashMap::new();
    for gc in by_address.values() {
        *types.entry(Gc::debug_name(*gc)).or_default() += 1;
    }
    let mut types: Vec<_> = types.into_iter().collect();
    types.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    let line: Vec<String> = types.iter().take(14).map(|(t, n)| format!("{n} {}", t.split('<').next().unwrap_or(t).rsplit("::").next().unwrap_or(t))).collect();
    tracing::info!(target: "avm_trace", "LEAKTYPES {}", line.join(", "));
    let mut copies: HashMap<String, usize> = HashMap::new();
    for gc in by_address.values() {
        if Gc::debug_name(*gc).contains("avm2::class::ClassData") {
            let class = unsafe { std::mem::transmute::<Gc<'_, ()>, crate::avm2::Class<'_>>(*gc) };
            *copies.entry(class.name().local_name().to_string()).or_default() += 1;
        }
    }
    let mut copies: Vec<_> = copies.into_iter().collect();
    copies.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let line: Vec<String> = copies.iter().take(40).map(|(c, n)| format!("{n} {c}")).collect();
    tracing::info!(target: "avm_trace", "LEAKCOPIES {}", line.join(", "));
    let mut classes: HashMap<String, usize> = HashMap::new();
    for gc in finder.found.iter().filter(|gc| Gc::debug_name(**gc).contains("MovieClipData")) {
        *classes.entry(class_of_clip(unsafe { clip_of(*gc) })).or_default() += 1;
    }
    let mut classes: Vec<_> = classes.into_iter().collect();
    classes.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    let line: Vec<String> = classes.iter().take(25).map(|(c, n)| format!("{n} {c}")).collect();
    tracing::info!(target: "avm_trace", "LEAKCLASSES {}", line.join(", "));
    let skip = std::env::var("RUFFLE_LEAKSKIP").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
    for gc in finder.found.iter().skip(skip).take(4) {
        let mut at = address(*gc);
        let mut line = String::new();
        while at != 0 {
            let via = finder.via.get(&at).map(|v| format!(" [{v}]")).unwrap_or_default();
            line = format!(" <-{via} {}{line}", describe(by_address[&at]));
            at = finder.seen[&at];
        }
        tracing::info!(target: "avm_trace", "LEAKPATH root{line}");
    }
}
