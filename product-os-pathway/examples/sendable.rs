use product_os_pathway::{service_fn, RequestContext, Service};
use std::convert::Infallible;

fn main() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .build()
        .unwrap();
    runtime.block_on(async {
        let service = service_fn(|number: u32| async move { Ok::<_, Infallible>(number + 1) });
        let context = RequestContext::new();
        let task = tokio::spawn(async move { service.execute(41, &context).await.unwrap() });
        assert_eq!(task.await.unwrap(), 42);
    });
}
