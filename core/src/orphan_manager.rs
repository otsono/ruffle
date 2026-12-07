//! Special handling for AVM2 orphan objects

use crate::context::UpdateContext;
use crate::display_object::{DisplayObject, DisplayObjectWeak, TDisplayObject};
use gc_arena::{Collect, Mutation};
use std::rc::Rc;

/// The list of 'orphan' objects - these objects have no parent,
/// so we need to manually run their frames in `run_all_phases_avm2` to match
/// Flash's behavior. Clips are added to this list with `add_orphan_movie`.
/// and are removed automatically by `cleanup_dead_orphans`.
///
/// We store `DisplayObjectWeak`, since we don't want to keep these objects
/// alive if they would otherwise be garbage-collected. The movie will
/// stop ticking whenever garbage collection runs if there are no more
/// strong references around (this matches Flash's behavior).
#[derive(Collect)]
#[collect(no_drop)]
pub struct OrphanManager<'gc> {
    orphans: Rc<Vec<DisplayObjectWeak<'gc>>>,

    /// Whether an orphan, or one of its children, may have a frame to construct.
    /// While this isn't set, every orphan has been constructed since anything changed,
    /// so `construct_frames` doesn't have to visit them.
    needs_construction: bool,

    /// Whether an orphan was added since the list was last cleaned up.
    /// Only objects that were just added can have to be removed right away
    /// (see `cleanup_dead_orphans`); the rest is skipped by `each_orphan_obj`.
    needs_cleanup: bool,
}

impl<'gc> OrphanManager<'gc> {
    fn orphans_mut(&mut self) -> &mut Vec<DisplayObjectWeak<'gc>> {
        Rc::make_mut(&mut self.orphans)
    }

    /// Adds a `MovieClip` to the orphan list. In AVM2, movies advance their
    /// frames even when they are not on a display list. Unfortunately,
    /// multiple SWFS rely on this behavior, so we need to match Flash's
    /// behavior. This should not be called manually - `movie_clip` will
    /// call it when necessary.
    pub fn add_orphan_obj(&mut self, dobj: DisplayObject<'gc>) {
        // A new orphan has not been constructed yet.
        self.needs_construction = true;
        self.needs_cleanup = true;

        // Note: comparing pointers is correct because GcWeak keeps its allocation alive,
        // so the pointers can't overlap by accident.
        if self
            .orphans
            .iter()
            .all(|d| !std::ptr::eq(d.as_ptr(), dobj.as_ptr()))
        {
            self.orphans_mut().push(dobj.downgrade());
        }
    }

    /// To be called when an orphan, or one of its children, may have a frame to construct.
    pub fn mark_needs_construction(&mut self) {
        self.needs_construction = true;
    }

    /// Runs `construct_frame` for the orphans, unless none of them has anything to construct.
    pub fn construct_frames(context: &mut UpdateContext<'gc>) {
        if !context.orphan_manager.needs_construction {
            // REVIEW CHECK: what the skipped walk would have found to do.
            if check_skips() {
                let mut missed = 0;
                Self::each_orphan_obj(context, |orphan, _| {
                    if orphan.needs_frame_construction() {
                        missed += 1;
                    }
                });
                if missed > 0 {
                    report_skip(&format!("orphan walk skipped with {missed} orphans to construct"));
                }
            }
            return;
        }

        // Anything that comes up while the orphans are constructed sets this again.
        context.orphan_manager.needs_construction = false;

        let mut unfinished = false;
        Self::each_orphan_obj(context, |orphan, context| {
            orphan.construct_frame(context);
            unfinished |= orphan.needs_frame_construction();
        });

        if unfinished {
            context.orphan_manager.needs_construction = true;
        }
    }

    pub fn each_orphan_obj(
        context: &mut UpdateContext<'gc>,
        mut f: impl FnMut(DisplayObject<'gc>, &mut UpdateContext<'gc>),
    ) {
        // Clone the Rc before iterating over it. Any modifications must go through
        // `Rc::make_mut` in `orphan_objects_mut`, which will leave this `Rc` unmodified.
        // This ensures that any orphan additions/removals done by `f` will not affect
        // the iteration in this method.
        let orphan_objs: Rc<_> = context.orphan_manager.orphans.clone();

        for orphan in orphan_objs.iter() {
            if let Some(dobj) = valid_orphan(*orphan, context.gc()) {
                f(dobj, context);
            }
        }
    }

    /// Like `cleanup_dead_orphans`, for the end of a goto: it does nothing when no orphan was added since
    /// the last cleanup, which is almost always the case, and visiting every orphan for nothing is
    /// what a goto would otherwise do.
    pub fn cleanup_dead_orphans_after_goto(&mut self, mc: &Mutation<'gc>) {
        if self.needs_cleanup {
            self.cleanup_dead_orphans(mc);
        } else if check_skips() {
            // REVIEW CHECK: orphans the skipped cleanup would have dropped while they still run.
            let dropped = self
                .orphans
                .iter()
                .filter(|d| valid_orphan(**d, mc).is_some_and(|dobj| !dobj.placed_by_avm2_script()))
                .count();
            if dropped > 0 {
                report_skip(&format!("cleanup skipped that would drop {dropped} live orphans"));
            }
        }
    }

    /// Called at the end of `run_all_phases_avm2` - removes any movies
    /// that have been garbage collected, or are no longer orphans
    /// (they've since acquired a parent).
    pub fn cleanup_dead_orphans(&mut self, mc: &Mutation<'gc>) {
        self.needs_cleanup = false;
        self.orphans_mut().retain(|d| {
            if let Some(dobj) = valid_orphan(*d, mc) {
                // All clips that become orphaned (have their parent removed, or start out with no parent)
                // get added to the orphan list. However, there's a distinction between clips
                // that are removed from a RemoveObject tag, and clips that are removed from ActionScript.
                //
                // Clips removed from a RemoveObject tag only stay on the orphan list until the end
                // of the frame - this lets them run a framescript (with 'this.parent == null')
                // before they're removed. After that, they're removed from the orphan list,
                // and will not be run in any way.
                //
                // Clips removed from ActionScript stay on the orphan list, and will be run
                // indefinitely (if there are no remaining strong references, they will eventually
                // be garbage collected).
                //
                // To detect this, we check 'placed_by_avm2_script'. This flag get set to 'true'
                // for objects constructed from ActionScript, and for objects moved around
                // in the timeline (add/remove child, swap depths) by ActionScript. A
                // RemoveObject tag will only affect objects instantiated by the timeline,
                // which have not been moved in the displaylist by ActionScript. Therefore,
                // any orphan we see that has 'placed_by_avm2_script()' should stay on the orphan
                // list, because it was not removed by a RemoveObject tag.
                dobj.placed_by_avm2_script()
            } else {
                false
            }
        });
    }
}

impl Default for OrphanManager<'_> {
    fn default() -> Self {
        Self {
            orphans: Rc::new(Vec::new()),
            // Nothing is known about an orphan that hasn't been added yet.
            needs_construction: true,
            needs_cleanup: false,
        }
    }
}

/// If the provided `DisplayObjectWeak` should have frames run, returns
/// Some(clip) with an upgraded `MovieClip`.
/// If this returns `None`, the entry should be removed from the orphan list.
fn valid_orphan<'gc>(
    dobj: DisplayObjectWeak<'gc>,
    mc: &Mutation<'gc>,
) -> Option<DisplayObject<'gc>> {
    dobj.upgrade(mc).filter(|dobj| dobj.parent().is_none())
}

// REVIEW CHECK, not for upstream: RUFFLE_CHECK_SKIPS=log (to RUFFLE_CHECK_LOG) or =panic.
fn check_skips() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("RUFFLE_CHECK_SKIPS").is_some())
}

fn report_skip(what: &str) {
    if std::env::var("RUFFLE_CHECK_SKIPS").as_deref() == Ok("panic") {
        panic!("REVIEW CHECK: {what}");
    }
    use std::io::Write;
    if let Some(path) = std::env::var_os("RUFFLE_CHECK_LOG")
        && let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path)
    {
        let _ = writeln!(file, "{what}");
    }
}
