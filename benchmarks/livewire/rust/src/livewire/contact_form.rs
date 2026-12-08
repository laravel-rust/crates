use laravel_livewire::prelude::*;

#[derive(Default, Component)]
pub struct ContactForm {
    #[validate(required, min_length(3))]
    pub name: String,
    #[validate(required, email)]
    pub email: String,
    #[validate(required, max_length(1000))]
    pub message: String,
    pub sent: bool,
}

#[component(title = "Contact form")]
impl ContactForm {
    #[action]
    async fn submit(&mut self) -> laravel::Result<()> {
        self.validate().await?;

        self.sent = true;
        Ok(())
    }
}
