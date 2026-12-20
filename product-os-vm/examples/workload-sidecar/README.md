# Routed workload sidecar

This is the supported way to add an arbitrary OCI application to the routed
workload boundary. `relay-app` shares the network namespace of
`relay-workload`, whose entrypoint installs a TUN route before declaring itself
healthy. The application has no TUN device, `NET_ADMIN`, SOCKS credential,
OAuth credential, CA material, or direct device identity.

The relay container is intentionally separate from the application image.
Updating application software does not rebuild or modify relay transport
software, and an application compromise cannot reconfigure the route.

## Start a one-shot workload

First provide an authenticated SOCKS5 endpoint and the numeric host gateway
that must bypass the TUN route:

```bash
export PRODUCT_OS_VM_SOCKS5_PROXY='socks5://username:password@<numeric-host-gateway>:1081'
export PRODUCT_OS_VM_PROXY_BYPASS='<numeric-host-gateway>/32'
export PRODUCT_OS_VM_GATEWAY_BYPASS='<numeric-host-gateway>/32'
```

Then run any pinned OCI image and command:

```bash
cd product-os-vm
PRODUCT_OS_WORKLOAD_IMAGE=curlimages/curl:8.12.1 \
PRODUCT_OS_WORKLOAD_COMMAND='curl --fail --silent --show-error https://example.com/' \
docker compose -f examples/workload-sidecar/compose.yaml up --build --abort-on-container-exit
```

For a long-running service, omit `--abort-on-container-exit` and set the
application's ports, volumes, user, and command in a copied Compose override.
Keep `network_mode: service:relay-workload`; changing it gives the application
its own network namespace and bypasses the relay TUN.

The stock template invokes the application through `/bin/sh`. For a distroless
image or one with a non-shell entrypoint, copy the Compose file and replace
only `relay-app.command`; retain its network mode and hardening settings.

## Containerd / Colima

Start Colima with containerd and set the three `PRODUCT_OS_VM_*` networking
variables from the main Product OS VM README. The launcher invokes Colima's
guest `nerdctl compose` for its standard workload commands. The authenticated
SOCKS URL belongs only to `relay-workload`; do not add it to the application
service or commit it.

The template fails closed: relay-app waits for a healthy TUN route, and the
relay entrypoint terminates its workload command if the tunnel exits.

## Teardown

Stop only this workload project when it is no longer needed:

```bash
docker compose -f examples/workload-sidecar/compose.yaml down
```

This does not stop the host relay agent, gateway, mobile relay, or another
workload project.
