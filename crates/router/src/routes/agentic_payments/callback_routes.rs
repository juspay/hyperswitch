#[cfg(feature = "oltp")]
use actix_web::{web, Resource};

#[cfg(feature = "oltp")]
use crate::routes::agentic_payments;
use crate::{
    consts,
    routes::callback_tokens::{CallbackFields, CallbackUrl, CALLBACK_TOKEN},
};

const SESSION_ID: &str = "{session_id}";

#[derive(Clone, Copy, Debug)]
pub enum AgenticInstructionCallbackRoute {
    RedirectResponse,
}

impl AgenticInstructionCallbackRoute {
    pub const fn name(self) -> &'static str {
        match self {
            Self::RedirectResponse => "agentic_instruction_callback_redirect_response",
        }
    }

    /// Path within the `/v1/agentic-instructions` scope.
    pub fn path(self) -> String {
        self.with_callback_token(SESSION_ID, CALLBACK_TOKEN)
    }

    fn with_callback_token(self, session_id: &str, token: &str) -> String {
        match self {
            Self::RedirectResponse => {
                format!("/sessions/{session_id}/redirect/token/{token}/response")
            }
        }
    }

    pub fn redirect_response_url(base_url: &str, session_id: &str) -> CallbackUrl {
        AgenticInstructionCallbackFields::RedirectResponse(session_id).create_url(base_url)
    }

    #[cfg(feature = "oltp")]
    pub fn resource(self) -> Resource {
        let resource = web::resource(self.path());
        match self {
            Self::RedirectResponse => {
                resource.route(web::get().to(agentic_payments::instruction_return))
            }
        }
    }
}

/// Route identity plus the approval session it is for.
#[derive(Clone, Copy)]
pub enum AgenticInstructionCallbackFields<'a> {
    RedirectResponse(&'a str),
}

impl AgenticInstructionCallbackFields<'_> {
    fn route(self) -> AgenticInstructionCallbackRoute {
        match self {
            Self::RedirectResponse(_) => AgenticInstructionCallbackRoute::RedirectResponse,
        }
    }

    fn create_url(self, base_url: &str) -> CallbackUrl {
        CallbackUrl::new(&self, |token| match self {
            Self::RedirectResponse(session_id) => format!(
                "{base_url}{}{}",
                consts::AGENTIC_INSTRUCTIONS_PATH,
                self.route().with_callback_token(session_id, token)
            ),
        })
    }
}

impl CallbackFields for AgenticInstructionCallbackFields<'_> {
    fn route_name(&self) -> &'static str {
        self.route().name()
    }

    fn resource_id(&self) -> &str {
        match self {
            Self::RedirectResponse(session_id) => session_id,
        }
    }
}
