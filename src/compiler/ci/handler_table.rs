//! The exception table of a method (ciExceptionHandlerStream).

use crate::class_loader::attributes::Code;

#[derive(Default)]
pub(crate) struct HandlerTable(Vec<HandlerRange>);

struct HandlerRange {
    bcis: std::ops::Range<usize>,
    handler: usize,
    /// The name of the class. None: it catches all.
    catch_type: Option<String>,
}

impl HandlerTable {
    pub(crate) fn new(code: &Code) -> Self {
        HandlerTable(code.exception_ranges().into_iter().zip(code.catch_types())
            .map(|((start, end, handler, _), name)| HandlerRange { bcis: start..end, handler, catch_type: name.map(String::from) }).collect())
    }
    /// The bcis of all handlers.
    pub(crate) fn handlers(&self) -> impl Iterator<Item = usize> + '_ { self.0.iter().map(|h| h.handler) }
    /// The bcis of the handlers that an exception at `bci` can go to, each once.
    pub(crate) fn covering(&self, bci: usize) -> Vec<usize> {
        let mut all = vec![];
        for (handler, _) in self.covering_with_types(bci) { if !all.contains(&handler) { all.push(handler); } }
        all
    }
    /// The same with what each of them catches, in the order in which they are asked.
    pub(crate) fn covering_with_types(&self, bci: usize) -> Vec<(usize, Option<&str>)> {
        let mut all = vec![];
        for h in self.0.iter().filter(|h| h.bcis.contains(&bci)) {
            all.push((h.handler, h.catch_type.as_deref()));
            if h.catch_type.is_none() { break; }
        }
        all
    }
}
