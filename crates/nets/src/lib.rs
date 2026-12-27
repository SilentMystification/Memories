//! Runs small neural networks for pictures on any graphics card, with the same shaders as
//! everything else that is drawn. Only what the models of this program need: see
//! [`plan`] for the steps. The processor does the same with the crate `rten`.

mod host;
mod kernels;
mod onnx;
mod plan;

use memories_gpu::{wgpu, Gpu};
use onnx::Graph;
use plan::Plan;
use std::collections::HashMap;
use std::fmt;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Mutex, PoisonError, TryLockError};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

fn error(what: impl Into<String>) -> Error {
    Error(what.into())
}

/// Sizes of pictures for which everything is kept ready.
const MOST_PLANS: usize = 3;

pub struct Net {
    gpu: Gpu,
    graph: Graph,
    outputs: Vec<String>,
    ready: Mutex<Ready>,
}

#[derive(Default)]
struct Ready {
    /// By their text, because many steps are the same.
    pipelines: HashMap<String, wgpu::ComputePipeline>,
    weights: HashMap<String, wgpu::Buffer>,
    /// The one that was used last is at the end.
    plans: Vec<([usize; 3], Plan)>,
}

impl Net {
    /// A model in the format ONNX. `outputs` are the names of what it should say, or all of
    /// its outputs if there are none.
    pub fn new(gpu: Gpu, model: &[u8], outputs: &[&str]) -> Result<Self, Error> {
        let graph = Graph::read(model).ok_or_else(|| error("the model cannot be read"))?;
        let outputs = match outputs {
            [] => graph.outputs.clone(),
            some => some.iter().map(|name| (*name).to_owned()).collect(),
        };
        Ok(Self {
            gpu,
            graph,
            outputs,
            ready: Mutex::default(),
        })
    }

    pub fn gpu(&self) -> &Gpu {
        &self.gpu
    }

    /// `values` are layers of `height` by `width`; `shape` says how many layers and these two.
    /// Waits for others that use it.
    pub fn run(&self, shape: [usize; 3], values: &[f32]) -> Result<Vec<Vec<f32>>, Error> {
        let mut ready = self.ready.lock().unwrap_or_else(PoisonError::into_inner);
        self.guarded(&mut ready, shape, values)
    }

    /// The same, or `None` if somebody else uses it now.
    pub fn try_run(
        &self,
        shape: [usize; 3],
        values: &[f32],
    ) -> Option<Result<Vec<Vec<f32>>, Error>> {
        let mut ready = match self.ready.try_lock() {
            Ok(ready) => ready,
            Err(TryLockError::Poisoned(ready)) => ready.into_inner(),
            Err(TryLockError::WouldBlock) => return None,
        };
        Some(self.guarded(&mut ready, shape, values))
    }

    /// A lost graphics card, or a shader that its driver does not accept, panics in wgpu.
    fn guarded(
        &self,
        ready: &mut Ready,
        shape: [usize; 3],
        values: &[f32],
    ) -> Result<Vec<Vec<f32>>, Error> {
        let run = AssertUnwindSafe(|| self.run_with(ready, shape, values));
        catch_unwind(run).unwrap_or_else(|_| Err(error("the graphics card failed")))
    }

    fn run_with(
        &self,
        ready: &mut Ready,
        shape: [usize; 3],
        values: &[f32],
    ) -> Result<Vec<Vec<f32>>, Error> {
        if values.len() != shape.iter().product::<usize>() || values.is_empty() {
            return Err(error("the picture has another size"));
        }
        let known = ready.plans.iter().position(|(size, _)| *size == shape);
        let plan = match known {
            Some(at) => ready.plans.remove(at).1,
            None => {
                if ready.plans.len() == MOST_PLANS {
                    ready.plans.remove(0);
                }
                Plan::new(
                    &self.gpu,
                    &self.graph,
                    &self.outputs,
                    shape,
                    (&mut ready.pipelines, &mut ready.weights),
                )?
            }
        };
        let found = plan.run(&self.gpu, &self.graph, &self.outputs, values, shape);
        ready.plans.push((shape, plan));
        found
    }
}
