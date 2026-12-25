//! Lets another engine plugin run a game on VOXEL's world: it registers a
//! maker from its module's `link`, and VOXEL calls the driver it makes.

use crate::{Error, Host, Value, World};
use std::{collections::BTreeMap, sync::Mutex};

/// A game running on one voxel world, from its start to its stop.
pub trait WorldDriver {
    /// One fixed step, before the world's own. `viewer` is the first actor the
    /// world streams around.
    fn step(&mut self, host: &Host, world: &mut World, viewer: &str, dt: f32);

    /// Where the viewer stands, when the driver knows it before the scene does.
    fn viewer(&self) -> Option<[f64; 3]> {
        None
    }

    /// Mesh and pose effects for the assemblies this step moved.
    fn effects(&mut self) -> Vec<Value> {
        Vec::new()
    }

    /// Whether the driver moves the assemblies itself, so VOXEL leaves them still.
    fn moves_assemblies(&self) -> bool {
        false
    }

    /// The run ended: the last chance to save. An error goes to the run log.
    fn stop(&mut self, _host: &Host, _world: &World) -> Result<(), Error> {
        Ok(())
    }
}

/// Makes a driver for a world that just started, or none to leave it alone.
pub type MakeDriver = fn(&World) -> Option<Box<dyn WorldDriver>>;

static MAKERS: Mutex<BTreeMap<String, MakeDriver>> = Mutex::new(BTreeMap::new());

/// Offers `plugin`'s driver to every world this process starts.
pub fn register(plugin: &str, make: MakeDriver) {
    if let Ok(mut makers) = MAKERS.lock() {
        makers.insert(plugin.to_string(), make);
    }
}

/// The driver of the first plugin, by id, that wants this world.
pub(crate) fn make(world: &World) -> Option<Box<dyn WorldDriver>> {
    let makers: Vec<MakeDriver> = MAKERS.lock().ok()?.values().copied().collect();
    makers.into_iter().find_map(|make| make(world))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Settings;

    struct Still;
    impl WorldDriver for Still {
        fn step(&mut self, _: &Host, _: &mut World, _: &str, _: f32) {}
    }

    #[test]
    fn a_driver_takes_only_the_worlds_it_wants() {
        register("com.example.driver-test", |world| {
            (world.settings.seed == 7741).then(|| Box::new(Still) as Box<dyn WorldDriver>)
        });
        let world = |seed| {
            World::new(&Settings {
                seed,
                ..Settings::default()
            })
            .unwrap()
        };
        assert!(make(&world(7741)).is_some());
        assert!(make(&world(7742)).is_none());
    }
}
