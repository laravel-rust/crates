use laravel::view::{View, data, view};
use laravel_livewire::prelude::*;

use crate::models::Contact;

#[derive(Default, Component)]
pub struct Contacts {
    pub search: String,
}

#[component(title = "Contacts")]
impl Contacts {
    async fn render(&self) -> laravel::Result<View> {
        // The same query as the PHP component's: name or email like %search%, by id, 25 rows.
        let pattern = format!("%{}%", self.search);
        let contacts = Contact::query()
            .when(!self.search.is_empty(), |query| {
                query.filter(Contact::name.like(&pattern) | Contact::email.like(&pattern))
            })
            .order_by(Contact::id)
            .limit(25)
            .get()
            .await?;

        Ok(view("livewire.contacts", data! { contacts }))
    }
}
