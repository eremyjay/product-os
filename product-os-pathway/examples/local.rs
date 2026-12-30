use product_os_pathway::{service_fn_with_context, MetadataBuilder, RequestContext, Service};
use std::{convert::Infallible, rc::Rc};

fn main() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    runtime.block_on(async {
        let greeting = Rc::new(String::from("hello"));
        let service = service_fn_with_context(move |name: String, context: RequestContext| {
            let greeting = greeting.clone();
            async move {
                let region = context
                    .metadata()
                    .and_then(|m| m.get("region"))
                    .unwrap_or("unknown");
                Ok::<_, Infallible>(format!("{greeting}, {name} ({region})"))
            }
        });
        let mut metadata = MetadataBuilder::new(1, 32);
        metadata.insert("region", "west").unwrap();
        let context = RequestContext::new().with_metadata(metadata.build());
        assert_eq!(
            service.execute("Ada".to_owned(), &context).await.unwrap(),
            "hello, Ada (west)"
        );
    });
}
