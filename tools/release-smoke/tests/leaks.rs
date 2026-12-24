#![cfg(unix)]

use release_smoke::packaged::host_home_leak;
use std::path::PathBuf;

#[test]
fn npms_stack_trace_through_its_own_files_under_the_host_home_is_not_a_leak() {
    let home = "/Users/runner";
    let node_bin = PathBuf::from("/Users/runner/hostedtoolcache/node/22.18.0/arm64/bin");
    let passed_in = [node_bin, PathBuf::from("/usr/bin"), PathBuf::from("/bin")];
    let said = "npm error code ECONNREFUSED
npm error syscall connect
npm error errno ECONNREFUSED
npm error FetchError: request to http://127.0.0.1:9/langspan failed, reason: connect ECONNREFUSED 127.0.0.1:9
npm error     at ClientRequest.<anonymous> (/Users/runner/hostedtoolcache/node/22.18.0/arm64/lib/node_modules/npm/node_modules/minipass-fetch/lib/index.js:130:14)
npm error     at ClientRequest.emit (node:events:518:28)
npm error     at emitErrorEvent (node:_http_client:104:11)
npm error     at _destroy (node:_http_client:898:9)
npm error     at onSocketNT (node:_http_client:918:5)
npm error     at process.processTicksAndRejections (node:internal/process/task_queues:91:21) {
npm error   code: 'ECONNREFUSED',
npm error   errno: 'ECONNREFUSED',
npm error   syscall: 'connect',
npm error   address: '127.0.0.1',
npm error   port: 9,
npm error   type: 'system'
npm error }
npm error
npm error If you are behind a proxy, please make sure that the
npm error 'proxy' config is set properly.  See: 'npm help config'
npm error A complete log of this run can be found in: /private/tmp/rs-10857-2/user/.npm/_logs/2026-12-10T23_22_37_964Z-debug-0.log
";
    assert!(
        !host_home_leak(said, home, &passed_in),
        "npm's own package files beside the passed-in node bin dir are not a host-home leak"
    );
    assert!(host_home_leak(
        "npm error enoent /Users/runner/hostedtoolcache/node/22.18.0/arm64/lib/node_modules/other/x.js",
        home,
        &passed_in
    ));
    assert!(host_home_leak(
        "npm error read /Users/runner/.npmrc",
        home,
        &passed_in
    ));
}
