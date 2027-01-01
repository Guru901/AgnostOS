//! Cooperative kernel task scheduler.
//!
//! The scheduler owns heap-backed task stacks and wake-up deadlines. Tasks
//! can use short [`TaskAction`] callbacks or stackful entry functions.
//! Dispatch is cooperative and currently limited to one CPU.

use alloc::boxed::Box;
#[cfg(target_os = "uefi")]
use core::sync::atomic::{AtomicPtr, Ordering};
use core::{cell::UnsafeCell, fmt};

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
///
/// Do not dispatch, yield, or block from inside this closure. The closure must
/// also leave the `Scheduler` value in place. In particular, it must not use
/// `core::mem::replace`, `core::mem::swap`, or equivalent operations to move
/// or replace the value. A running task's [`Dispatch`] keeps raw pointers to
/// its boxed context and stack in this scheduler until dispatch finishes.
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
    /// Waiting for another task to finish or be cancelled.
    Joining {
        target: TaskId,
    },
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
    /// Wait for the specified task to terminate.
    Join(TaskId),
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

/// Wait for another task to finish. Returns an error if it was cancelled,
/// the ID is invalid, or the wait would create a cycle. Call from a task.
pub fn join(target: TaskId) -> Result<(), SchedulerError> {
    if with_scheduler(|scheduler| scheduler.join_status(target))? {
        return Ok(());
    }
    suspend(TaskAction::Join(target))?;
    with_scheduler(|scheduler| {
        let current = scheduler.current.ok_or(SchedulerError::NotInTask)?;
        let task = scheduler.tasks[current.index]
            .as_mut()
            .ok_or(SchedulerError::InvalidTask)?;
        task.join_result.take().ok_or(SchedulerError::InvalidTask)?
    })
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
    TaskCancelled,
    JoinDeadlock,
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
            Self::TaskCancelled => "joined task was cancelled",
            Self::JoinDeadlock => "joining would create a task wait cycle",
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
    join_result: Option<Result<(), SchedulerError>>,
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

/// A bounded cooperative scheduler with heap-backed task stacks and contexts.
pub struct Scheduler {
    tasks: [Option<Task>; MAX_TASKS],
    stacks: [Option<TaskStack>; MAX_TASKS],
    contexts: [Option<Box<UnsafeCell<TaskContext>>>; MAX_TASKS],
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
            contexts: [const { None }; MAX_TASKS],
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
            join_result: None,
        });
        self.stacks[index] = Some(TaskStack::new());
        self.contexts[index] = Some(Box::new(UnsafeCell::new(TaskContext::new())));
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

    // Returns true when the target has already finished.
    fn join_status(&self, target: TaskId) -> Result<bool, SchedulerError> {
        let current = self.current.ok_or(SchedulerError::NotInTask)?;
        let mut cursor = target;
        for _ in 0..MAX_TASKS {
            if cursor == current {
                return Err(SchedulerError::JoinDeadlock);
            }
            let task = self
                .valid_task(cursor)?
                .ok_or(SchedulerError::InvalidTask)?;
            match task.state {
                TaskState::Finished => return Ok(true),
                TaskState::Cancelled => return Err(SchedulerError::TaskCancelled),
                TaskState::Joining { target } => cursor = target,
                _ => return Ok(false),
            }
        }
        Err(SchedulerError::JoinDeadlock)
    }

    fn notify_joiners(&mut self, target: TaskId, result: Result<(), SchedulerError>) {
        for task in self.tasks.iter_mut().flatten() {
            if task.state == (TaskState::Joining { target }) {
                task.join_result = Some(result);
                task.state = TaskState::Ready;
            }
        }
    }

    /// Cancels a task that has not already terminated.
    pub fn cancel(&mut self, task: TaskId) -> Result<(), SchedulerError> {
        let task_slot = self.valid_task(task)?.ok_or(SchedulerError::InvalidTask)?;
        if task_slot.state == TaskState::Running {
            return Err(SchedulerError::Busy);
        }
        if !matches!(task_slot.state, TaskState::Finished | TaskState::Cancelled) {
            let Some(task_slot) = self.tasks[task.index].as_mut() else {
                return Err(SchedulerError::InvalidTask);
            };
            task_slot.state = TaskState::Cancelled;
            self.notify_joiners(task, Err(SchedulerError::TaskCancelled));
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
        self.contexts[task.index] = None;
        self.stacks[task.index] = None;
        Ok(())
    }

    /// Snapshot a context only when the task is not running.
    #[must_use]
    pub fn context(&self, task: TaskId) -> Option<TaskContext> {
        if self.state(task)? == TaskState::Running {
            return None;
        }
        let cell = self.contexts.get(task.index)?.as_ref()?;
        // SAFETY: a non-running context cannot be switched while this scheduler
        // is borrowed. The scheduler lock protects access to the slot.
        Some(unsafe { *cell.get() })
    }

    /// Returns the stack of a non-running task.
    #[must_use]
    pub fn stack(&self, task: TaskId) -> Option<&TaskStack> {
        if self.state(task)? == TaskState::Running {
            return None;
        }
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

    /// Select a task while holding the scheduler lock. Its context and stack
    /// stay allocated until dispatch finishes, even if another task uses the
    /// scheduler in the meantime.
    fn prepare(&mut self, now: u64) -> Result<Option<Dispatch>, SchedulerError> {
        if self.current.is_some() {
            return Err(SchedulerError::Busy);
        }
        self.wake_expired(now);
        let Some(index) = self.find_next_ready() else {
            return Ok(None);
        };
        let id = TaskId {
            index,
            generation: self.generations[index],
        };
        let task = self.tasks[index]
            .as_mut()
            .ok_or(SchedulerError::InvalidTask)?;
        let cell = self.contexts[index]
            .as_ref()
            .ok_or(SchedulerError::InvalidTask)?;
        let context = cell.get();
        #[cfg(target_os = "uefi")]
        // SAFETY: this ready task is not executing and the scheduler is locked.
        unsafe {
            if (*context).stack_pointer == 0 {
                let stack = self.stacks[index]
                    .as_mut()
                    .ok_or(SchedulerError::InvalidTask)?;
                (*context).stack_pointer = stack.initialize_frame(&*context);
            }
        }
        task.state = TaskState::Running;
        self.current = Some(id);
        Ok(Some(Dispatch {
            id,
            entry: task.entry,
            context,
        }))
    }

    fn finish(
        &mut self,
        dispatch: &Dispatch,
        action: TaskAction,
        now: u64,
    ) -> Result<(), SchedulerError> {
        if self.current != Some(dispatch.id) {
            return Err(SchedulerError::InvalidTask);
        }
        let join_status = match action {
            TaskAction::Join(target) => Some(self.join_status(target)),
            _ => None,
        };
        let task = self.tasks[dispatch.id.index]
            .as_mut()
            .ok_or(SchedulerError::InvalidTask)?;
        if task.state != TaskState::Running {
            return Err(SchedulerError::InvalidTask);
        }
        task.state = match action {
            TaskAction::Yield => TaskState::Ready,
            TaskAction::SleepUntil(until) if until <= now => TaskState::Ready,
            TaskAction::SleepUntil(until) => TaskState::Sleeping { until },
            TaskAction::Block => TaskState::Blocked,
            TaskAction::Join(target) => match join_status {
                Some(Ok(false)) => TaskState::Joining { target },
                Some(Ok(true)) => {
                    task.join_result = Some(Ok(()));
                    TaskState::Ready
                }
                Some(Err(error)) => {
                    task.join_result = Some(Err(error));
                    TaskState::Ready
                }
                None => return Err(SchedulerError::InvalidTask),
            },
            TaskAction::Exit => TaskState::Finished,
        };
        if action == TaskAction::Exit {
            self.notify_joiners(dispatch.id, Ok(()));
        }
        self.current = None;
        self.next = (dispatch.id.index + 1) % MAX_TASKS;
        Ok(())
    }

    #[cfg(test)]
    fn run_next(&mut self, now: u64) -> Result<Option<TaskId>, SchedulerError> {
        let Some(dispatch) = self.prepare(now)? else {
            return Ok(None);
        };
        let action = match dispatch.entry {
            Entry::Step(step) => step(),
            Entry::Stackful(_) => return Err(SchedulerError::Unsupported),
        };
        self.finish(&dispatch, action, now)?;
        Ok(Some(dispatch.id))
    }

    #[cfg(test)]
    fn run_ready(&mut self, now: u64, budget: usize) -> Result<usize, SchedulerError> {
        let mut count = 0;
        while count < budget && self.run_next(now)?.is_some() {
            count += 1;
        }
        Ok(count)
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
                TaskState::Blocked | TaskState::Joining { .. } => stats.blocked += 1,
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

/// A prepared task owns no scheduler borrow. The running state prevents its
/// context or stack from being reclaimed while dispatch is in progress.
struct Dispatch {
    id: TaskId,
    entry: Entry,
    context: *mut TaskContext,
}

#[cfg_attr(feature = "profiling", agnostos_profile_macro::not_profiled)]
fn execute(dispatch: &Dispatch) -> Result<TaskAction, SchedulerError> {
    #[cfg(target_os = "uefi")]
    {
        if !ACTIVE.load(Ordering::Acquire).is_null() {
            return Err(SchedulerError::Busy);
        }
        let mut scheduler_context = TaskContext::new();
        let mut active = Active {
            scheduler: &mut scheduler_context,
            task: dispatch.context,
            entry: dispatch.entry,
            action: TaskAction::Yield,
        };
        ACTIVE.store(&mut active, Ordering::Release);
        // SAFETY: the running state keeps the boxed context and stack alive.
        // No scheduler borrow or lock is held while the task executes.
        unsafe {
            context::switch(&mut scheduler_context, dispatch.context);
        }
        ACTIVE.store(core::ptr::null_mut(), Ordering::Release);
        Ok(active.action)
    }
    #[cfg(not(target_os = "uefi"))]
    {
        let _ = dispatch.context;
        match dispatch.entry {
            Entry::Step(step) => Ok(step()),
            Entry::Stackful(task) => {
                let _ = task;
                Err(SchedulerError::Unsupported)
            }
        }
    }
}

/// Dispatch one kernel task without holding the scheduler lock across execution.
#[cfg_attr(feature = "profiling", agnostos_profile_macro::not_profiled)]
pub fn run_next(now: u64) -> Result<Option<TaskId>, SchedulerError> {
    let Some(dispatch) = with_scheduler(|scheduler| scheduler.prepare(now))? else {
        return Ok(None);
    };
    let result = execute(&dispatch);
    let action = result.as_ref().copied().unwrap_or(TaskAction::Yield);
    with_scheduler(|scheduler| {
        scheduler.finish(&dispatch, action, crate::timer::ticks().max(now))
    })?;
    result?;
    Ok(Some(dispatch.id))
}

/// Dispatch up to `budget` tasks, releasing the lock between each dispatch.
#[cfg_attr(feature = "profiling", agnostos_profile_macro::not_profiled)]
pub fn run_ready(now: u64, budget: usize) -> Result<usize, SchedulerError> {
    let mut count = 0;
    while count < budget && run_next(now)?.is_some() {
        count += 1;
    }
    Ok(count)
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
    fn running_task_cannot_be_reclaimed_or_inspected() {
        let mut scheduler = Scheduler::new();
        let task = scheduler.spawn(first_task).unwrap();
        let dispatch = scheduler.prepare(0).unwrap().unwrap();
        assert_eq!(scheduler.current(), Some(task));
        assert_eq!(scheduler.state(task), Some(TaskState::Running));
        assert_eq!(scheduler.cancel(task), Err(SchedulerError::Busy));
        assert_eq!(scheduler.reap(task), Err(SchedulerError::TaskNotFinished));
        assert!(scheduler.context(task).is_none());
        assert!(scheduler.stack(task).is_none());
        assert!(matches!(scheduler.prepare(0), Err(SchedulerError::Busy)));
        scheduler.finish(&dispatch, TaskAction::Yield, 0).unwrap();
        assert_eq!(scheduler.state(task), Some(TaskState::Ready));
        assert!(scheduler.context(task).is_some());
    }

    #[test]
    fn joiners_wake_on_completion_even_after_reap() {
        let mut scheduler = Scheduler::new();
        let waiter = scheduler.spawn(yielding_task).unwrap();
        let target = scheduler.spawn(exiting_task).unwrap();
        let dispatch = scheduler.prepare(0).unwrap().unwrap();
        assert_eq!(
            scheduler.join_status(waiter),
            Err(SchedulerError::JoinDeadlock)
        );
        assert_eq!(scheduler.join_status(target), Ok(false));
        scheduler
            .finish(&dispatch, TaskAction::Join(target), 0)
            .unwrap();
        assert_eq!(scheduler.state(waiter), Some(TaskState::Joining { target }));
        let dispatch = scheduler.prepare(0).unwrap().unwrap();
        assert_eq!(dispatch.id, target);
        scheduler.finish(&dispatch, TaskAction::Exit, 0).unwrap();
        scheduler.reap(target).unwrap();
        assert_eq!(scheduler.state(waiter), Some(TaskState::Ready));
        assert_eq!(
            scheduler.tasks[waiter.index].unwrap().join_result,
            Some(Ok(()))
        );
    }

    #[test]
    fn joiners_receive_cancellation_and_reject_cycles_and_invalid_ids() {
        let mut scheduler = Scheduler::new();
        let first = scheduler.spawn(yielding_task).unwrap();
        let second = scheduler.spawn(yielding_task).unwrap();
        let dispatch = scheduler.prepare(0).unwrap().unwrap();
        scheduler
            .finish(&dispatch, TaskAction::Join(second), 0)
            .unwrap();
        let dispatch = scheduler.prepare(0).unwrap().unwrap();
        assert_eq!(dispatch.id, second);
        assert_eq!(
            scheduler.join_status(first),
            Err(SchedulerError::JoinDeadlock)
        );
        scheduler.finish(&dispatch, TaskAction::Yield, 0).unwrap();
        scheduler.cancel(second).unwrap();
        scheduler.reap(second).unwrap();
        assert_eq!(scheduler.state(first), Some(TaskState::Ready));
        assert_eq!(
            scheduler.tasks[first.index].unwrap().join_result,
            Some(Err(SchedulerError::TaskCancelled))
        );
        let dispatch = scheduler.prepare(0).unwrap().unwrap();
        assert_eq!(
            scheduler.join_status(second),
            Err(SchedulerError::InvalidTask)
        );
        scheduler.finish(&dispatch, TaskAction::Yield, 0).unwrap();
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
