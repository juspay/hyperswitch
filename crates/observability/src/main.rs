use error_stack::ResultExt;
use observability::{
    build_state,
    errors::{ConfigurationError, ObservabilityResult},
    settings, start_server,
};
use router_env::logger;

#[actix_web::main]
async fn main() -> ObservabilityResult<()> {
    let cmd_line = <settings::CmdLineConf as clap::Parser>::parse();

    #[allow(clippy::expect_used)]
    let conf = settings::Settings::with_config_path(cmd_line.config_path)
        .expect("Unable to construct application configuration");
    #[allow(clippy::expect_used)]
    conf.validate()
        .expect("Failed to validate observability configuration");

    #[allow(clippy::print_stdout)] // The logger has not yet been initialized
    #[cfg(feature = "vergen")]
    {
        println!(
            "Starting observability (Version: {})",
            router_env::git_tag!()
        );
    }

    let _guard = router_env::setup(
        &conf.log,
        router_env::service_name!(),
        [router_env::service_name!(), "actix_server"],
    )
    .change_context(ConfigurationError::LoggerSetupFailed)?;

    let state = build_state(conf).await?;
    let host = state.conf.server.host.clone();
    let (server, port) = start_server(state)?;
    logger::info!("Observability started on {host}:{port}");
    server.await.map_err(ConfigurationError::from)?;
    Ok(())
}
