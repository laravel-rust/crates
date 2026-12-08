use laravel_livewire::prelude::*;

#[derive(Default, Component)]
pub struct Child {
    pub number: u32,
    pub done: bool,
}

#[component]
impl Child {
    #[action]
    fn toggle(&mut self) {
        self.done = !self.done;
    }
}
