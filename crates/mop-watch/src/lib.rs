pub mod compose;
pub mod composite;
pub mod docker;
pub mod fake;
pub mod ring_buffer;
pub mod systemd;
pub mod traits;

pub use compose::ComposeCollector;
pub use composite::CompositeCollector;
pub use docker::DockerCollector;
pub use fake::FakeResourceCollector;
pub use ring_buffer::ResourceLogBuffer;
pub use systemd::SystemdCollector;
pub use traits::{
    DockerContainerCandidate, LogLine, ResourceCollector, ResourceDetail, ResourceEvent,
    SystemdUnitCandidate,
};
