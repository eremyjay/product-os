// This probe must fail without legacy-api and pass with it under Axum.
use product_os_routing::Path as RouterPath;
use product_os_server::Path as ServerPath;

fn native_registration(
    server: &mut product_os_server::ProductOSServer<
        (),
        product_os_async_executor::TokioExecutor,
        tokio::runtime::Handle,
    >,
) {
    server.add_backend_get("/", || async { "ok" });
}

fn main() {
    let _: Option<RouterPath<String>> = None;
    let _: Option<ServerPath<String>> = None;
}
