#[cfg(feature = "oltp")]
use actix_web::{web, Resource};

use crate::routes::callback_tokens::{CallbackFields, CallbackUrl, CALLBACK_TOKEN};
#[cfg(feature = "oltp")]
use crate::routes::payment_methods;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PaymentMethodCallbackRoute {
    RedirectResponse,
}

impl PaymentMethodCallbackRoute {
    pub const fn name(self) -> &'static str {
        match self {
            Self::RedirectResponse => "payment_method_session_callback_redirect_response",
        }
    }

    /// Path within the `/{payment_method_session_id}` scope.
    pub fn path(self) -> String {
        self.with_callback_token(CALLBACK_TOKEN)
    }

    fn with_callback_token(self, token: &str) -> String {
        match self {
            Self::RedirectResponse => format!("/redirect/token/{token}/response"),
        }
    }

    pub fn redirect_response_url(
        base_url: &str,
        payment_methods_prefix: &str,
        fields: &PaymentMethodSessionCallbackPath,
    ) -> CallbackUrl {
        PaymentMethodCallbackFields::RedirectResponse(fields)
            .create_url(base_url, payment_methods_prefix)
    }

    #[cfg(feature = "oltp")]
    pub fn resource(self) -> Resource {
        let resource = web::resource(self.path()).name(self.name());
        match self {
            Self::RedirectResponse => {
                resource.route(web::get().to(payment_methods::agentic_card_return))
            }
        }
    }
}

#[derive(Debug, serde::Deserialize)]
pub struct PaymentMethodSessionCallbackPath {
    pub payment_method_session_id: common_utils::id_type::GlobalPaymentMethodSessionId,
}

/// Route identity plus its concrete, already-validated path parameters.
#[derive(Clone, Copy)]
pub enum PaymentMethodCallbackFields<'a> {
    RedirectResponse(&'a PaymentMethodSessionCallbackPath),
}

impl PaymentMethodCallbackFields<'_> {
    fn route(self) -> PaymentMethodCallbackRoute {
        match self {
            Self::RedirectResponse(_) => PaymentMethodCallbackRoute::RedirectResponse,
        }
    }

    fn create_url(self, base_url: &str, payment_methods_prefix: &str) -> CallbackUrl {
        CallbackUrl::new(&self, |token| {
            let path = self.route().with_callback_token(token);
            match self {
                Self::RedirectResponse(fields) => format!(
                    "{base_url}/{payment_methods_prefix}/payment-method-sessions/{}{path}",
                    fields.payment_method_session_id.get_string_repr()
                ),
            }
        })
    }
}

impl CallbackFields for PaymentMethodCallbackFields<'_> {
    fn route_name(&self) -> &'static str {
        self.route().name()
    }

    fn resource_id(&self) -> &str {
        match self {
            Self::RedirectResponse(path) => path.payment_method_session_id.get_string_repr(),
        }
    }
}
