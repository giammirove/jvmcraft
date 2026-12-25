//! The thread "Notification Thread", which tells the listeners of java.lang.management about
//! thresholds and collections (HotSpot's notificationThread.cpp)

use color_eyre::eyre::Result;

use super::jvm::{vm, vm_mut, JavaThread, RegisteredThread};
use super::memory_service::{wait_for_requests, GcNotification, SensorChange, FIRST_COLLECTOR, MANAGERS};
use super::types::Slot;

const SENSOR: &str = "sun/management/Sensor";
const COLLECTOR: &str = "com/sun/management/internal/GarbageCollectorExtImpl";

/// NotificationThread::initialize
pub(crate) fn start(starter: &mut JavaThread) -> std::io::Result<()> {
    RegisteredThread::start_system(starter, "Notification Thread", |thread| loop {
        let (changes, notification) = wait_for_requests();
        thread.transition_from_native();
        for change in changes { thread.ignoring_exceptions(|thread| thread.change_sensor(&change)); }
        if let Some(notification) = notification { thread.ignoring_exceptions(|thread| thread.send_gc_notification(&notification)); }
        thread.transition_to_native(false);
    })
}

impl JavaThread {
    /// GCNotifier::sendNotification: an exception must not end the thread.
    fn ignoring_exceptions(&mut self, action: impl FnOnce(&mut Self) -> Result<()>) {
        let result = action(self);
        if let Err(e) = result { self.report_to_exception(&e); }
        self.pending_exception.take();
    }

    /// SensorInfo::trigger and clear
    fn change_sensor(&mut self, change: &SensorChange) -> Result<()> {
        match *change {
            SensorChange::Trigger { sensor, count, usage } => {
                let usage = self.memory_usage_object(usage)?;
                let sensor = Slot::obj_ref(vm!(self, heap).vm_global(sensor));
                self.call_and_resolve_method(SENSOR, "trigger", "(ILjava/lang/management/MemoryUsage;)V", &[sensor, Slot::int(count), usage])?;
            }
            SensorChange::Clear { sensor, count } => {
                let sensor = Slot::obj_ref(vm!(self, heap).vm_global(sensor));
                self.call_and_resolve_method(SENSOR, "clear", "(I)V", &[sensor, Slot::int(count)])?;
            }
        }
        Ok(())
    }

    /// GCNotifier::sendNotificationInternal
    fn send_gc_notification(&mut self, notification: &GcNotification) -> Result<()> {
        let manager = FIRST_COLLECTOR + notification.collector;
        // Who listens has got the bean from there.
        let Some(beans) = vm!(self, memory_beans).get() else { return Ok(()) };
        let bean = beans[0][manager];
        let recv = Slot::obj_ref(vm!(self, heap).vm_global(bean));
        let builder = self.call_and_resolve_method_unbox(COLLECTOR, "getGcInfoBuilder", "()Lcom/sun/management/internal/GcInfoBuilder;", &[recv])?;
        self.check_pending()?;
        let info = self.gc_info(builder.as_ref(), &notification.stat)?;
        let info = self.gc_root(info.as_ref());
        let mut texts = [Slot::NULL; 3];
        for (slot, text) in texts.iter_mut().zip([MANAGERS[manager].name, notification.action(), notification.cause]) {
            *slot = Slot::obj_ref(vm!(self, heap).alloc_string(vm_mut!(self, class_loader), text)?);
        }
        let [name, action, cause] = texts;
        let recv = Slot::obj_ref(vm!(self, heap).vm_global(bean));
        self.call_and_resolve_method(COLLECTOR, "createGCNotification",
            "(JLjava/lang/String;Ljava/lang/String;Ljava/lang/String;Lcom/sun/management/GcInfo;)V",
            &[recv, Slot::long(notification.timestamp), name, action, cause, Slot::obj_ref(info.get())])?;
        Ok(())
    }
}
