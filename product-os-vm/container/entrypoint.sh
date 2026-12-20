#!/bin/sh
set -eu

required() {
  variable="$1"
  eval "value=\${$variable:-}"
  if [ -z "$value" ]; then
    echo "product-os-vm: missing $variable" >&2
    exit 64
  fi
}

required PRODUCT_OS_VM_SOCKS5_PROXY
required PRODUCT_OS_VM_PROXY_BYPASS
required PRODUCT_OS_VM_GATEWAY_BYPASS
workload_pid=""
tunnel_pid=""
adapter_pid=""
cleanup() {
  [ -z "$workload_pid" ] || kill "$workload_pid" 2>/dev/null || true
  [ -z "$tunnel_pid" ] || kill "$tunnel_pid" 2>/dev/null || true
  [ -z "$adapter_pid" ] || kill "$adapter_pid" 2>/dev/null || true
  wait "$workload_pid" 2>/dev/null || true
  wait "$tunnel_pid" 2>/dev/null || true
}
trap 'cleanup' INT TERM EXIT

# The host-side relay agent owns OAuth and publishes this already-authenticated
# endpoint. The VM intentionally treats it as an opaque transport URL.
proxy_url="$PRODUCT_OS_VM_SOCKS5_PROXY"

# Keep the host agent's authenticated endpoint behind this namespace's
# loopback-only adapter. The adapter carries TCP through ordinary SOCKS and
# carries UDP/DNS/QUIC through the agent's authenticated framed UDP channel.
# `tun2proxy` therefore never needs a guest-reachable host UDP socket.
product-os-vm-socks-adapter &
adapter_pid="$!"
for _ in $(seq 1 50); do
  if ! kill -0 "$adapter_pid" 2>/dev/null; then
    wait "$adapter_pid"
    exit 1
  fi
  sleep 0.1
done

tun2proxy-bin --setup --exit-on-fatal-error \
  --proxy "socks5://127.0.0.1:1080" \
  --bypass "$PRODUCT_OS_VM_PROXY_BYPASS" \
  --bypass "$PRODUCT_OS_VM_GATEWAY_BYPASS" \
  --dns virtual \
  --ipv6-enabled \
  --tcp-timeout 600 \
  --udp-timeout 60 \
  --verbosity info &
tunnel_pid="$!"

# `tun2proxy` may install either a literal default route or the equivalent
# 0.0.0.0/1 + 128.0.0.0/1 split route. In both cases the gateway's explicit
# bypass stays on eth0 so the agent's WSS connection cannot recursively enter
# its own TUN. Do not treat merely creating tun0 as proof that a workload is
# safe to start: the route must be present as well.
ipv4_tunnel_route_ready() {
  ip route show default | grep -q 'dev tun0' \
    || {
      ip route show 0.0.0.0/1 | grep -q 'dev tun0' \
        && ip route show 128.0.0.0/1 | grep -q 'dev tun0'
    }
}

# An absent IPv6 default route is fail-closed for IPv6. If a default route
# exists, it must point to tun0 before the workload is allowed to run.
ipv6_tunnel_route_ready() {
  ipv6_defaults="$(ip -6 route show default)"
  [ -z "$ipv6_defaults" ] || printf '%s\n' "$ipv6_defaults" | grep -q 'dev tun0'
}

# Wait until the tunnel either configures its routes or fails. The workload is
# not launched before the routing owner is live, avoiding an un-tunnelled startup
# request.
for _ in $(seq 1 50); do
  if ! kill -0 "$tunnel_pid" 2>/dev/null; then
    wait "$tunnel_pid"
    exit 1
  fi
  if ip link show tun0 >/dev/null 2>&1 \
    && ipv4_tunnel_route_ready \
    && ipv6_tunnel_route_ready; then
    break
  fi
  sleep 0.1
done

if ! ip link show tun0 >/dev/null 2>&1 \
  || ! ipv4_tunnel_route_ready \
  || ! ipv6_tunnel_route_ready; then
  echo "product-os-vm: relay TUN did not install a complete default route; refusing to launch workload" >&2
  exit 1
fi

if [ "$#" -eq 0 ]; then
  echo "product-os-vm: no workload command was supplied" >&2
  exit 64
fi
"$@" &
workload_pid="$!"

# The tunnel is the security boundary: if it exits, terminate the workload instead
# of allowing the workload to continue after routes have been restored.
while kill -0 "$workload_pid" 2>/dev/null && kill -0 "$tunnel_pid" 2>/dev/null; do
  sleep 1
done

if ! kill -0 "$tunnel_pid" 2>/dev/null; then
  echo "product-os-vm: relay TUN process exited; stopping workload fail-closed" >&2
  kill "$workload_pid" 2>/dev/null || true
  wait "$workload_pid" 2>/dev/null || true
  wait "$tunnel_pid" 2>/dev/null || true
  exit 1
fi

wait "$workload_pid"
