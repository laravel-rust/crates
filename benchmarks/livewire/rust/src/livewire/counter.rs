use laravel_livewire::prelude::*;

#[derive(Default, Component)]
pub struct Counter {
    pub count: i64,
}

#[component(title = "Counter")]
impl Counter {
    #[action]
    fn increment(&mut self) {
        self.count += 1;
    }
}
