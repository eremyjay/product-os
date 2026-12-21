"""Run a live PF smoke test in a fresh, disposable Tart macOS VM."""

import argparse
import atexit
import ipaddress
import os
import pathlib
import plistlib
import shutil
import socket
import subprocess
import tempfile
import time
import uuid

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--disposable-vm', required=True, help='Running disposable VM name. Its PF rules will be replaced.')
parser.add_argument('--tart', default=shutil.which('tart'), help='Path to Tart')
parser.add_argument('--ipv6', action='store_true', help='Test IPv6 instead of IPv4.')
parser.add_argument('--binary', type=pathlib.Path,
                    default=pathlib.Path(__file__).resolve().parents[1] / 'target/release/pos-port-knock')
args = parser.parse_args()
if not args.disposable_vm.startswith('product-os-pf-validation'):
    parser.error('the disposable VM name must start with product-os-pf-validation')
if not args.tart or not args.binary.is_file():
    parser.error('Tart and the release binary are required')
temporary = tempfile.TemporaryDirectory(prefix='product-os-pf-validation-')
base = pathlib.Path(temporary.name)
tart = args.tart
vm = args.disposable_vm
guest = '/private/tmp/product-os-pf-validation-' + uuid.uuid4().hex
binary = args.binary.resolve()
env = os.environ.copy()

def run(args, data=None, timeout=60):
    result = subprocess.run(args, input=data, capture_output=True, env=env, timeout=timeout)
    if result.returncode:
        raise RuntimeError(f'{args[0:4]} failed ({result.returncode}): {result.stderr.decode(errors="replace")[:1500]} {result.stdout.decode(errors="replace")[:1500]}')
    return result.stdout

def remote(*args, data=None):
    return run([tart, 'exec', *(['-i'] if data is not None else []), vm, *args], data)

def put(name, data):
    remote('/bin/sh', '-c', 'umask 077\ncat > "$1"', 'sh', guest + '/' + name, data=data)

def plist(label, args, interval=None):
    value = {'Label': label, 'ProgramArguments': args,
             'StandardOutPath': guest + '/' + label + '.out',
             'StandardErrorPath': guest + '/' + label + '.err'}
    if interval is None:
        value['RunAtLoad'] = True
    else:
        value['StartInterval'] = interval
        value['RunAtLoad'] = True
    return plistlib.dumps(value)

model = remote('/usr/sbin/sysctl', '-n', 'hw.model').decode().strip()
if not model.startswith('VirtualMac'):
    raise RuntimeError(f'Refusing to change PF on a machine with model {model!r}')
remote('/usr/bin/sudo', '-n', '/usr/bin/true')
for label in ('com.product-os-pf-validation-daemon', 'com.product-os-pf-validation-echo',
              'com.product-os.port-knock-expire'):
    existing = subprocess.run([tart, 'exec', vm, '/usr/bin/sudo', '-n', '/bin/launchctl',
                               'print', 'system/' + label],
                              env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    if existing.returncode == 0:
        raise RuntimeError('A validation job already exists. Use a fresh disposable VM.')

def stop_jobs():
    for label in ('com.product-os-pf-validation-daemon', 'com.product-os-pf-validation-echo',
                  'com.product-os.port-knock-expire'):
        try:
            remote('/usr/bin/sudo', '-n', '/bin/launchctl', 'bootout', 'system/' + label)
        except (RuntimeError, subprocess.TimeoutExpired):
            pass

listener = r'''
#include <arpa/inet.h>
#include <netinet/in.h>
#include <sys/socket.h>
#include <sys/select.h>
#include <unistd.h>
#include <stdlib.h>
static int bind_port(int kind, int port) {
#ifdef TEST_IPV6
    int fd = socket(AF_INET6, kind, 0);
    int yes = 1;
    setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &yes, sizeof(yes));
    setsockopt(fd, IPPROTO_IPV6, IPV6_V6ONLY, &yes, sizeof(yes));
    struct sockaddr_in6 addr = {0};
    addr.sin6_family = AF_INET6;
    addr.sin6_addr = in6addr_any;
    addr.sin6_port = htons(port);
#else
    int fd = socket(AF_INET, kind, 0);
    int yes = 1;
    setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &yes, sizeof(yes));
    struct sockaddr_in addr = {0};
    addr.sin_family = AF_INET;
    addr.sin_addr.s_addr = htonl(INADDR_ANY);
    addr.sin_port = htons(port);
#endif
    if (fd < 0 || bind(fd, (struct sockaddr *)&addr, sizeof(addr)) < 0) exit(2);
    return fd;
}
int main(void) {
    int tcp = bind_port(SOCK_STREAM, 32171), udp = bind_port(SOCK_DGRAM, 32172);
    if (listen(tcp, 8) < 0) return 3;
    for (;;) {
        fd_set fds; FD_ZERO(&fds); FD_SET(tcp, &fds); FD_SET(udp, &fds);
        if (select((tcp > udp ? tcp : udp) + 1, &fds, 0, 0, 0) < 0) continue;
        if (FD_ISSET(tcp, &fds)) {
            int client = accept(tcp, 0, 0);
            char byte;
            if (client >= 0) {
                if (read(client, &byte, 1) == 1) write(client, &byte, 1);
                close(client);
            }
        }
        if (FD_ISSET(udp, &fds)) {
            struct sockaddr_storage peer; socklen_t size = sizeof(peer); char byte;
            if (recvfrom(udp, &byte, 1, 0, (struct sockaddr *)&peer, &size) == 1)
                sendto(udp, &byte, 1, 0, (struct sockaddr *)&peer, size);
        }
    }
}
'''
(base / 'echo.c').write_text(listener)
run(['/usr/bin/clang', '-mmacosx-version-min=15.0', *(['-DTEST_IPV6'] if args.ipv6 else []),
     str(base / 'echo.c'), '-o', str(base / 'echo')])
key = base / 'test.key'
key.write_text(os.urandom(32).hex())
key.chmod(0o600)
control_bind = '[::]:40500' if args.ipv6 else '0.0.0.0:40500'
config = f'''[daemon]
control_bind = "{control_bind}"
state_dir = "{guest}/state"
lease_default_seconds = 3

[[services]]
id = "tcp"
transport = "tcp"
port = 32171
max_lease_seconds = 3

[[services]]
id = "udp"
transport = "udp"
port = 32172
max_lease_seconds = 3

[[credentials]]
id = "tester"
method = "hmac_spa_v1"
secret_file = "{guest}/test.key"
services = ["tcp", "udp"]
max_lease_seconds = 3
'''
remote('/bin/mkdir', '-m', '700', guest)
put('pos-port-knock', binary.read_bytes())
put('echo', (base / 'echo').read_bytes())
put('test.key', key.read_bytes())
put('config.toml', config.encode())
put('pf.conf', b'block in all\nanchor "com.product-os/port-knock"\n'
               b'pass in inet6 proto icmp6 all\n'
               b'pass in proto tcp to any port 32171 no state\n'
               b'pass in proto udp to any port { 32172, 40500 } no state\n'
               b'pass out all keep state\n')
put('expiry.plist', plist('com.product-os.port-knock-expire',
                         [guest + '/pos-port-knock', 'expire', '--config', guest + '/config.toml'], 5))
put('daemon.plist', plist('com.product-os-pf-validation-daemon',
                         [guest + '/pos-port-knock', 'serve', '--config', guest + '/config.toml']))
put('echo.plist', plist('com.product-os-pf-validation-echo', [guest + '/echo']))
setup = f'''set -eu
base={guest}
chown -R root:wheel "$base"
chmod 700 "$base"
chmod 644 "$base/"*.plist
chmod 700 "$base/pos-port-knock" "$base/echo"
mkdir -p "$base/state"
"$base/pos-port-knock" check-pf --config "$base/config.toml"
/sbin/pfctl -f "$base/pf.conf"
if ! /sbin/pfctl -s info | /usr/bin/grep -q 'Status: Enabled'; then
    /sbin/pfctl -e
fi
"$base/pos-port-knock" pf-rules --config "$base/config.toml" --output "$base/anchor.pf"
/sbin/pfctl -a com.product-os/port-knock -f "$base/anchor.pf"
/bin/launchctl bootstrap system "$base/expiry.plist"
/bin/launchctl bootstrap system "$base/echo.plist"
/bin/launchctl bootstrap system "$base/daemon.plist"
'''
put('setup.sh', setup.encode())
atexit.register(stop_jobs)
remote('/usr/bin/sudo', '-n', '/bin/bash', guest + '/setup.sh')
for attempt in range(30):
    try:
        remote('/usr/bin/sudo', '-n', '/usr/bin/grep', '-q', 'port-knock daemon started',
               guest + '/com.product-os-pf-validation-daemon.out')
        break
    except RuntimeError:
        time.sleep(1)
else:
    details = remote('/usr/bin/sudo', '-n', '/bin/cat',
                     guest + '/com.product-os-pf-validation-daemon.err')
    raise RuntimeError('Daemon did not start: ' + details.decode(errors='replace')[:1500])
if args.ipv6:
    interfaces = remote('/sbin/ifconfig', 'en0').decode()
    candidates = [line.split()[1].split('%')[0] for line in interfaces.splitlines()
                  if line.strip().startswith('inet6 ')]
    address = next((value for value in candidates if not ipaddress.ip_address(value).is_link_local), None)
    if not address:
        raise RuntimeError('The guest has no routable IPv6 address.')
else:
    address = run([tart, 'ip', vm]).decode().strip()
family = socket.AF_INET6 if args.ipv6 else socket.AF_INET
with socket.socket(family, socket.SOCK_DGRAM) as route:
    route.connect((address, 40500))
    source = route.getsockname()[0]
print('Guest', address, 'source', source, flush=True)

def reachable(kind):
    typ, port = (socket.SOCK_STREAM, 32171) if kind == 'tcp' else (socket.SOCK_DGRAM, 32172)
    try:
        with socket.socket(family, typ) as sock:
            sock.settimeout(1.2)
            sock.connect((address, port))
            sock.sendall(b'X')
            return sock.recv(1) == b'X'
    except (OSError, TimeoutError):
        return False

def expect(kind, expected, label):
    actual = reachable(kind)
    if actual != expected:
        raise RuntimeError(f'{label}: {kind} reachable={actual}, expected={expected}')
    print(label, kind, 'PASS', flush=True)

def knock(kind):
    endpoint = f'[{address}]:40500' if args.ipv6 else address + ':40500'
    run([str(binary), 'knock', '--server', endpoint, '--credential', 'tester',
         '--service', kind, '--key', str(key), '--source-ip', source])

time.sleep(2)
for kind in ('tcp', 'udp'):
    expect(kind, False, 'before authorization')
for kind in ('tcp', 'udp'):
    knock(kind)
    expect(kind, True, 'after authorization')
time.sleep(9)
for kind in ('tcp', 'udp'):
    expect(kind, False, 'after expiry')
for kind in ('tcp', 'udp'):
    knock(kind)
    expect(kind, True, 'before daemon crash')
remote('/usr/bin/sudo', '-n', '/bin/launchctl', 'kill', 'SIGKILL',
       'system/com.product-os-pf-validation-daemon')
remote('/usr/bin/sudo', '-n', '/bin/launchctl', 'bootout', 'system/com.product-os-pf-validation-daemon')
time.sleep(10)
for kind in ('tcp', 'udp'):
    expect(kind, False, 'after independent expiry')
print('LIVE MACOS PF VALIDATION PASSED', flush=True)
