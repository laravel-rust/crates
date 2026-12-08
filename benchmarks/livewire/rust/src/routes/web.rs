use laravel::prelude::*;

use crate::livewire::children::Children;
use crate::livewire::contact_form::ContactForm;
use crate::livewire::contacts::Contacts;
use crate::livewire::counter::Counter;

pub fn routes(route: &mut Router) {
    route.get("/counter", laravel_livewire::page::<Counter>);
    route.get("/contacts", laravel_livewire::page::<Contacts>);
    route.get("/form", laravel_livewire::page::<ContactForm>);
    route.get("/children", laravel_livewire::page::<Children>);

    route.fallback(async || laravel::abort(404));
}
