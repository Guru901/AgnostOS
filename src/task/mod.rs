//! Cooperative kernel task scheduler.
//!
//! The scheduler owns heap-backed task stacks and wake-up deadlines. Tasks
//! can use short [`TaskAction`] callbacks or stackful entry functions.
//! Dispatch is cooperative and currently limited to one CPU.

use core::fmt;
#[cfg(target_os = "uefi")]
use core::sync::atomic::{AtomicPtr, Ordering};

#[cfg_attr(
    feature = "profiling",
    agnostos_profile_macro::profiled_module("src/task/context.rs")
)]
pub mod context;
#[cfg_attr(
    feature = "profiling",
    agnostos_profile_macro::profiled_module("src/task/stack.rs")
)]
pub mod stack;

use crate::globals::task::MAX_TASKS;
use context::TaskContext;
use spin::Mutex;
use stack::TaskStack;

/// Kernel scheduler storage. Individual task stacks are allocated on spawn.
static SCHEDULER: Mutex<Scheduler> = Mutex::new(Scheduler::new());

/// Runs `f` with exclusive access to the kernel scheduler.
/// The lock remains held during dispatch. Tasks must not call this function
/// or otherwise acquire the scheduler lock before yielding.
#[cfg_attr(feature = "profiling", agnostos_profile_macro::not_profiled)]
pub fn with_scheduler<F, R>(f: F) -> R
where
    F: FnOnce(&mut Scheduler) -> R,
{
    f(&mut SCHEDULER.lock())
}

/// Opaque task handle: slot index plus a generation that invalidates reaped IDs until it wraps.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TaskId {
    index: usize,
    generation: u32,
}

impl TaskId {
    #[must_use]
    pub const fn index(self) -> usize {
        self.index
    }
}

/// Lifecycle of a spawned slot. [`TaskAction`], [`Scheduler::wake_expired`], and explicit wake/cancel change it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TaskState {
    Ready,
    Running,
    /// Waiting for the scheduler tick in `until`; [`Scheduler::wake_expired`] resumes it.
    Sleeping {
        until: u64,
    },
    /// Waiting for [`Scheduler::wake`]; the tick clock does not resume it.
    Blocked,
    Finished,
    Cancelled,
}

/// Cooperative yield result returned by a [`TaskEntry`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TaskAction {
    /// Return control to the scheduler and remain runnable.
    Yield,
    /// Do not run this task again until the given scheduler tick.
    SleepUntil(u64),
    /// Block until another subsystem explicitly wakes this task.
    Block,
    /// Remove this task from future scheduling.
    Exit,
}

/// Function pointer used as a task body. It must return quickly; the scheduler
/// is cooperative and does not preempt this function.
pub type TaskEntry = fn() -> TaskAction;

#[derive(Clone, Copy)]
enum Entry {
    Step(TaskEntry),
    Stackful(fn()),
}

#[cfg(target_os = "uefi")]
struct Active {
    scheduler: *mut TaskContext,
    task: *mut TaskContext,
    entry: Entry,
    action: TaskAction,
}

// The kernel currently runs on one CPU. Only the executing task uses ACTIVE.
#[cfg(target_os = "uefi")]
static ACTIVE: AtomicPtr<Active> = AtomicPtr::new(core::ptr::null_mut());

#[cfg(target_os = "uefi")]
extern "sysv64" fn task_trampoline() -> ! {
    // SAFETY: dispatch installs ACTIVE before switching to the initial frame.
    let entry = unsafe { (*ACTIVE.load(Ordering::Acquire)).entry };
    match entry {
        Entry::Step(step) => loop {
            let action = step();
            let _ = suspend(action);
        },
        Entry::Stackful(task) => {
            task();
            let _ = suspend(TaskAction::Exit);
            loop {
                core::hint::spin_loop();
            }
        }
    }
}

#[cfg(not(target_os = "uefi"))]
extern "sysv64" fn task_trampoline() -> ! {
    loop {
        core::hint::spin_loop();
    }
}

/// Yield the current stackful task while preserving its local variables.
/// Tasks must not acquire the global scheduler lock during dispatch.
pub fn yield_now() -> Result<(), SchedulerError> {
    suspend(TaskAction::Yield)
}

/// Suspend the current task until the given timer tick.
pub fn sleep_until(tick: u64) -> Result<(), SchedulerError> {
    suspend(TaskAction::SleepUntil(tick))
}

/// Block the current task until explicitly woken.
pub fn block() -> Result<(), SchedulerError> {
    suspend(TaskAction::Block)
}

#[cfg(target_os = "uefi")]
fn suspend(action: TaskAction) -> Result<(), SchedulerError> {
    let active = ACTIVE.load(Ordering::Acquire);
    if active.is_null() {
        return Err(SchedulerError::NotInTask);
    }
    // SAFETY: ACTIVE and both contexts live on the suspended dispatcher and
    // task stacks. No other CPU or interrupt handler accesses them.
    unsafe {
        (*active).action = action;
        context::switch((*active).task, (*active).scheduler);
    }
    Ok(())
}

#[cfg(not(target_os = "uefi"))]
fn suspend(_: TaskAction) -> Result<(), SchedulerError> {
    Err(SchedulerError::NotInTask)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SchedulerError {
    NoTaskSlots,
    /// Index/generation does not match a live slot (including after [`Scheduler::reap`]).
    InvalidTask,
    TaskNotFinished,
    NotInTask,
    Busy,
    Unsupported,
}

impl fmt::Display for SchedulerError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::NoTaskSlots => "no task slots available",
            Self::InvalidTask => "invalid task identifier",
            Self::TaskNotFinished => "task has not finished",
            Self::NotInTask => "no task is running",
            Self::Busy => "a task is already running",
            Self::Unsupported => "stackful tasks require the kernel target",
        })
    }
}

/// Occupied scheduler slot: entry point plus the last recorded [`TaskState`].
#[derive(Clone, Copy)]
struct Task {
    entry: Entry,
    state: TaskState,
}

/// Counts of tasks in each [`TaskState`].
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SchedulerStats {
    pub task_count: usize,
    pub ready: usize,
    pub sleeping: usize,
    pub blocked: usize,
    pub running: usize,
    pub finished: usize,
    pub cancelled: usize,
}

impl SchedulerStats {
    /// Prints live scheduler occupancy to the kernel console.
    pub fn taskinfo() {
        let stats = with_scheduler(|scheduler| scheduler.stats());
        kprintln!("task slots:  {} / {}", stats.task_count, MAX_TASKS);
        kprintln!("ready:       {}", stats.ready);
        kprintln!("sleeping:    {}", stats.sleeping);
        kprintln!("blocked:     {}", stats.blocked);
        kprintln!("running:     {}", stats.running);
        kprintln!("finished:    {}", stats.finished);
        kprintln!("cancelled:   {}", stats.cancelled);
    }
}

/// A bounded, allocation-free cooperative scheduler.
pub struct Scheduler {
    tasks: [Option<Task>; MAX_TASKS],
    stacks: [Option<TaskStack>; MAX_TASKS],
    contexts: [TaskContext; MAX_TASKS],
    generations: [u32; MAX_TASKS],
    current: Option<TaskId>,
    next: usize,
}

impl Scheduler {
    /// Empty scheduler with every slot free. Safe to construct as a static.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            tasks: [None; MAX_TASKS],
            stacks: [const { None }; MAX_TASKS],
            contexts: [TaskContext::new(); MAX_TASKS],
            generations: [0; MAX_TASKS],
            current: None,
            next: 0,
        }
    }

    /// Adds a task in the ready state. IDs are unique across later [`Self::reap`] of the same slot.
    pub fn spawn(&mut self, entry: TaskEntry) -> Result<TaskId, SchedulerError> {
        self.spawn_entry(Entry::Step(entry))
    }

    /// Spawn a task that may yield or sleep from within its call stack.
    pub fn spawn_stackful(&mut self, entry: fn()) -> Result<TaskId, SchedulerError> {
        if !cfg!(target_os = "uefi") {
            return Err(SchedulerError::Unsupported);
        }
        self.spawn_entry(Entry::Stackful(entry))
    }

    fn spawn_entry(&mut self, entry: Entry) -> Result<TaskId, SchedulerError> {
        let Some((index, slot)) = self
            .tasks
            .iter_mut()
            .enumerate()
            .find(|(_, slot)| slot.is_none())
        else {
            return Err(SchedulerError::NoTaskSlots);
        };
        *slot = Some(Task {
            entry,
            state: TaskState::Ready,
        });
        self.stacks[index] = Some(TaskStack::new());
        self.generations[index] = self.generations[index].wrapping_add(1).max(1);
        Ok(TaskId {
            index,
            generation: self.generations[index],
        })
    }

    #[must_use]
    pub fn state(&self, task: TaskId) -> Option<TaskState> {
        Some(self.valid_task(task).ok()??.state)
    }

    #[must_use]
    pub const fn current(&self) -> Option<TaskId> {
        self.current
    }

    /// Wakes a blocked task. Sleeping tasks are woken by [`wake_expired`].
    pub fn wake(&mut self, task: TaskId) -> Result<(), SchedulerError> {
        let task_slot = self.valid_task(task)?.ok_or(SchedulerError::InvalidTask)?;
        if task_slot.state == TaskState::Blocked {
            let Some(task_slot) = self.tasks[task.index].as_mut() else {
                return Err(SchedulerError::InvalidTask);
            };
            task_slot.state = TaskState::Ready;
        }
        Ok(())
    }

    /// Cancels a task that has not already terminated.
    pub fn cancel(&mut self, task: TaskId) -> Result<(), SchedulerError> {
        let task_slot = self.valid_task(task)?.ok_or(SchedulerError::InvalidTask)?;
        if !matches!(task_slot.state, TaskState::Finished | TaskState::Cancelled) {
            let Some(task_slot) = self.tasks[task.index].as_mut() else {
                return Err(SchedulerError::InvalidTask);
            };
            task_slot.state = TaskState::Cancelled;
        }
        Ok(())
    }

    /// Reclaims a finished task slot so it can be reused by a later spawn.
    pub fn reap(&mut self, task: TaskId) -> Result<(), SchedulerError> {
        let slot = self.valid_task(task)?.ok_or(SchedulerError::InvalidTask)?;
        if !matches!(slot.state, TaskState::Finished | TaskState::Cancelled) {
            return Err(SchedulerError::TaskNotFinished);
        }
        self.tasks[task.index] = None;
        self.contexts[task.index] = TaskContext::new();
        self.stacks[task.index] = None;
        Ok(())
    }

    /// Saved CPU context for a task. Task stacks have stable heap addresses.
    #[must_use]
    pub fn context(&self, task: TaskId) -> Option<&TaskContext> {
        self.valid_task(task).ok()??;
        self.contexts.get(task.index)
    }

    /// Returns the stack owned by a task.
    #[must_use]
    pub fn stack(&self, task: TaskId) -> Option<&TaskStack> {
        self.valid_task(task).ok()??;
        self.stacks.get(task.index)?.as_ref()
    }

    /// Wakes all tasks whose sleep deadline has elapsed.
    pub fn wake_expired(&mut self, now: u64) {
        for task in self.tasks.iter_mut().flatten() {
            if let TaskState::Sleeping { until } = task.state
                && now >= until
            {
                task.state = TaskState::Ready;
            }
        }
    }

    /// Reports whether a task can run at `now`, including expired sleepers.
    #[must_use]
    pub fn has_runnable(&self, now: u64) -> bool {
        self.tasks.iter().flatten().any(|task| match task.state {
            TaskState::Ready => true,
            TaskState::Sleeping { until } => now >= until,
            _ => false,
        })
    }

    /// Runs at most one ready task and returns its identifier.
    ///
    /// The task is marked running before its entry is called. The returned
    /// [`TaskAction`] is the only way it leaves Running.
    #[cfg_attr(feature = "profiling", agnostos_profile_macro::not_profiled)]
    pub fn run_next(&mut self, now: u64) -> Result<Option<TaskId>, SchedulerError> {
        self.wake_expired(now);
        let Some(index) = self.find_next_ready() else {
            return Ok(None);
        };
        let task_id = TaskId {
            index,
            generation: self.generations[index],
        };
        self.current = Some(task_id);
        let entry = {
            let task = self.tasks[index]
                .as_mut()
                .ok_or(SchedulerError::InvalidTask)?;
            task.state = TaskState::Running;
            task.entry
        };

        #[cfg(target_os = "uefi")]
        let action = {
            if !ACTIVE.load(Ordering::Acquire).is_null() {
                self.current = None;
                self.tasks[index]
                    .as_mut()
                    .ok_or(SchedulerError::InvalidTask)?
                    .state = TaskState::Ready;
                return Err(SchedulerError::Busy);
            }
            if self.contexts[index].stack_pointer == 0 {
                let stack = self.stacks[index]
                    .as_mut()
                    .ok_or(SchedulerError::InvalidTask)?;
                self.contexts[index].stack_pointer = stack.initialize_frame(&self.contexts[index]);
            }
            let mut scheduler_context = TaskContext::new();
            let task_context = core::ptr::addr_of_mut!(self.contexts[index]);
            let mut active = Active {
                scheduler: &mut scheduler_context,
                task: task_context,
                entry,
                action: TaskAction::Yield,
            };
            ACTIVE.store(&mut active, Ordering::Release);
            // SAFETY: the stack is heap-backed and remains alive until reaping.
            // ACTIVE is cleared after returning to this dispatcher.
            unsafe {
                context::switch(&mut scheduler_context, task_context);
            }
            ACTIVE.store(core::ptr::null_mut(), Ordering::Release);
            active.action
        };
        #[cfg(not(target_os = "uefi"))]
        let action = match entry {
            Entry::Step(step) => step(),
            Entry::Stackful(task) => {
                let _ = task;
                return Err(SchedulerError::Unsupported);
            }
        };
        let task = self.tasks[index]
            .as_mut()
            .ok_or(SchedulerError::InvalidTask)?;
        task.state = match action {
            TaskAction::Yield => TaskState::Ready,
            TaskAction::SleepUntil(until) if until <= now => TaskState::Ready,
            TaskAction::SleepUntil(until) => TaskState::Sleeping { until },
            TaskAction::Block => TaskState::Blocked,
            TaskAction::Exit => TaskState::Finished,
        };
        self.current = None;
        self.next = (index + 1) % MAX_TASKS;
        Ok(Some(task_id))
    }

    /// Runs ready tasks until the scheduler is idle or `budget` dispatches
    /// have completed. A finite budget prevents a task that continually yields
    /// from starving the kernel's other work.
    #[cfg_attr(feature = "profiling", agnostos_profile_macro::not_profiled)]
    pub fn run_ready(&mut self, now: u64, budget: usize) -> Result<usize, SchedulerError> {
        let mut dispatched = 0;
        while dispatched < budget {
            if self.run_next(now)?.is_none() {
                break;
            }
            dispatched += 1;
        }
        Ok(dispatched)
    }

    /// Occupancy counters for the live slots.
    #[must_use]
    pub fn stats(&self) -> SchedulerStats {
        let mut stats = SchedulerStats::default();
        for task in self.tasks.iter().flatten() {
            stats.task_count += 1;
            match task.state {
                TaskState::Ready => stats.ready += 1,
                TaskState::Sleeping { .. } => stats.sleeping += 1,
                TaskState::Blocked => stats.blocked += 1,
                TaskState::Running => stats.running += 1,
                TaskState::Finished => stats.finished += 1,
                TaskState::Cancelled => stats.cancelled += 1,
            }
        }
        stats
    }

    fn find_next_ready(&self) -> Option<usize> {
        (0..MAX_TASKS)
            .map(|offset| (self.next + offset) % MAX_TASKS)
            .find(|&index| self.tasks[index].is_some_and(|task| task.state == TaskState::Ready))
    }

    fn valid_task(&self, task: TaskId) -> Result<Option<&Task>, SchedulerError> {
        if task.index >= MAX_TASKS || self.generations[task.index] != task.generation {
            return Err(SchedulerError::InvalidTask);
        }
        Ok(self.tasks[task.index].as_ref())
    }
}

impl Default for Scheduler {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::sync::atomic::{AtomicUsize, Ordering};

    static FIRST_RUNS: AtomicUsize = AtomicUsize::new(0);
    static SECOND_RUNS: AtomicUsize = AtomicUsize::new(0);

    fn first_task() -> TaskAction {
        FIRST_RUNS.fetch_add(1, Ordering::Relaxed);
        TaskAction::Yield
    }

    fn second_task() -> TaskAction {
        SECOND_RUNS.fetch_add(1, Ordering::Relaxed);
        TaskAction::Yield
    }

    #[test]
    fn schedules_ready_tasks_round_robin() {
        FIRST_RUNS.store(0, Ordering::Relaxed);
        SECOND_RUNS.store(0, Ordering::Relaxed);
        let mut scheduler = Scheduler::new();
        let first = scheduler.spawn(first_task).unwrap();
        let second = scheduler.spawn(second_task).unwrap();

        assert_eq!(scheduler.run_next(0).unwrap(), Some(first));
        assert_eq!(scheduler.run_next(0).unwrap(), Some(second));
        assert_eq!(scheduler.run_next(0).unwrap(), Some(first));
        assert_eq!(FIRST_RUNS.load(Ordering::Relaxed), 2);
        assert_eq!(SECOND_RUNS.load(Ordering::Relaxed), 1);
    }

    fn sleeping_task() -> TaskAction {
        TaskAction::SleepUntil(10)
    }

    #[test]
    fn sleeping_tasks_wake_at_their_deadline() {
        let mut scheduler = Scheduler::new();
        let task = scheduler.spawn(sleeping_task).unwrap();
        assert_eq!(scheduler.run_next(0).unwrap(), Some(task));
        assert_eq!(
            scheduler.state(task),
            Some(TaskState::Sleeping { until: 10 })
        );
        assert_eq!(scheduler.run_next(9).unwrap(), None);
        assert_eq!(scheduler.run_next(10).unwrap(), Some(task));
    }

    fn exiting_task() -> TaskAction {
        TaskAction::Exit
    }

    #[test]
    fn exiting_tasks_are_not_scheduled_again() {
        let mut scheduler = Scheduler::new();
        let task = scheduler.spawn(exiting_task).unwrap();
        assert_eq!(scheduler.run_next(0).unwrap(), Some(task));
        assert_eq!(scheduler.state(task), Some(TaskState::Finished));
        assert_eq!(scheduler.run_next(0).unwrap(), None);
        assert_eq!(scheduler.stats().task_count, 1);
    }

    fn blocking_task() -> TaskAction {
        TaskAction::Block
    }

    #[test]
    fn blocked_tasks_require_an_explicit_wake() {
        let mut scheduler = Scheduler::new();
        let task = scheduler.spawn(blocking_task).unwrap();
        assert_eq!(scheduler.run_next(0).unwrap(), Some(task));
        assert_eq!(scheduler.state(task), Some(TaskState::Blocked));
        assert_eq!(scheduler.run_next(0).unwrap(), None);
        scheduler.wake(task).unwrap();
        assert_eq!(scheduler.run_next(0).unwrap(), Some(task));
    }

    #[test]
    fn cancelled_tasks_can_be_reaped() {
        let mut scheduler = Scheduler::new();
        let task = scheduler.spawn(first_task).unwrap();
        scheduler.cancel(task).unwrap();
        assert_eq!(scheduler.state(task), Some(TaskState::Cancelled));
        scheduler.reap(task).unwrap();
        assert_eq!(scheduler.state(task), None);
    }

    #[test]
    fn dispatch_budget_prevents_a_yielding_task_from_monopolizing_the_loop() {
        let mut scheduler = Scheduler::new();
        scheduler.spawn(yielding_task).unwrap();
        assert_eq!(scheduler.run_ready(0, 3).unwrap(), 3);
        assert_eq!(scheduler.run_ready(0, 0).unwrap(), 0);
    }

    fn yielding_task() -> TaskAction {
        TaskAction::Yield
    }

    #[test]
    fn reaping_releases_a_slot_and_invalidates_the_old_id() {
        let mut scheduler = Scheduler::new();
        let old = scheduler.spawn(exiting_task).unwrap();
        scheduler.run_next(0).unwrap();
        scheduler.reap(old).unwrap();
        assert_eq!(scheduler.state(old), None);

        let replacement = scheduler.spawn(exiting_task).unwrap();
        assert_ne!(old, replacement);
        assert_eq!(
            scheduler.reap(replacement),
            Err(SchedulerError::TaskNotFinished)
        );
    }
}
