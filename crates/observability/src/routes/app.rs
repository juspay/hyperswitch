use actix_web::{web, Scope};
use hyperswitch_interfaces::secrets_interface::secret_state::RawSecret;

use super::health;
use crate::{db::Store, settings::Settings};

#[derive(Clone)]
pub struct AppState {
    pub store: Store,
    pub conf: Settings<RawSecret>,
}

pub struct Health;

impl Health {
    pub fn server(state: AppState) -> Scope {
        web::scope("/health")
            .app_data(web::Data::new(state))
            .service(web::resource("").route(web::get().to(health::get_health)))
    }
}
