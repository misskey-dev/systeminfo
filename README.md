# @misskey-dev/systeminfo

Retrieve system information (CPU, memory, network and disk I/O) from native APIs, for Node.js.

The package is a native addon written in Rust with [napi-rs](https://napi.rs/), built on [`sysinfo`](https://crates.io/crates/sysinfo) and [`netdev`](https://crates.io/crates/netdev). The shapes of the returned objects follow the [`systeminformation`](https://www.npmjs.com/package/systeminformation) package (`mem()`, `networkStats()`, `disksIO()`), but property names are camelCase, so it is not a drop-in replacement.

## Installation

```bash
pnpm add @misskey-dev/systeminfo
```

Prebuilt binaries are published as per-platform packages, and the right one is installed automatically through `optionalDependencies`. No Rust toolchain is needed to install the package.

## Usage

```ts
import {
  getCpuUsage,
  getMemoryUsage,
  getDefaultNetworkId,
  getNetworkUsage,
  getFileSystemUsage,
} from '@misskey-dev/systeminfo';

const cpu = await getCpuUsage(); // e.g. 12.5 (%)
const memory = await getMemoryUsage(); // bytes

const iface = await getDefaultNetworkId(); // e.g. "eth0"
const network = await getNetworkUsage(iface);
console.log(network.rxSec, network.txSec); // bytes per second

const disk = await getFileSystemUsage();
console.log(disk.rIoSec, disk.wIoSec); // bytes per second
```

## API

Every function is asynchronous and returns a `Promise`. Type definitions are in [`index.d.ts`](./index.d.ts).

### Sampling model

The addon keeps one shared sampler for the whole process. Rates (`rxSec`, `txSec`, `rIoSec`, `wIoSec`, `tIoSec`) are computed over the time since the **previous call** of the same function, and that interval is returned as `ms`. For the first call, the interval starts when the sampler was created (on the first call to any function). To get a meaningful rate, call the function periodically, for example once per second.

### `getCpuUsage(): Promise<number>`

Global CPU usage across all cores, as a percentage from `0` to `100`, measured over the time since the previous measurement.

The OS only keeps cumulative CPU time counters, so usage is computed from the difference between two readings, which must be at least `sysinfo`'s minimum update interval apart (200 ms on most platforms, 100 ms on FreeBSD). When the function is called again before that interval has passed, it returns the previous measurement without waiting, like `systeminformation` does. Only the very first call waits for the interval.

### `getCpuFlags(): Promise<string[]>`

The CPU feature flags detected at runtime, such as `sse4.2`, `avx2` or `aes`. Detection is implemented for x86 and x86-64 only; on other architectures the array is empty.

### `getMemoryUsage(): Promise<MemoryUsage>`

Memory and swap usage, in bytes.

| Property                                                | Description                                                             |
| ------------------------------------------------------- | ----------------------------------------------------------------------- |
| `total`, `free`, `used`, `available`                    | Physical memory                                                         |
| `active`                                                | Active memory. Falls back to `used` where it is not available           |
| `buffers`, `cached`, `slab`, `reclaimable`, `buffcache` | Kernel buffers and caches (`buffcache` = `buffers` + `cached` + `slab`) |
| `swaptotal`, `swapused`, `swapfree`                     | Swap                                                                    |
| `writeback?`, `dirty?`                                  | Pages being written back / waiting to be written back                   |

`active`, `buffers`, `cached`, `slab`, `reclaimable`, `writeback` and `dirty` are read from `/proc/meminfo` and are only available on Linux and Android. On other platforms the buffer and cache values are `0` and `writeback` and `dirty` are `undefined`.

### `getDefaultNetworkId(): Promise<string>`

The name of the network interface that holds the default route, for use with `getNetworkUsage()`. If it cannot be determined, the non-loopback interface with the most traffic is returned. Rejects when no interface is found.

On Windows, the name is the interface alias (for example `Ethernet`), not the adapter GUID.

### `getNetworkUsage(id: string): Promise<NetworkUsage>`

Traffic statistics for the interface `id`. The name is matched case-insensitively. Rejects when the interface does not exist.

| Property                 | Description                                                     |
| ------------------------ | --------------------------------------------------------------- |
| `iface`                  | Interface name                                                  |
| `operstate`              | Operational state (see below)                                   |
| `rxBytes`, `txBytes`     | Total bytes received / transmitted                              |
| `rxErrors`, `txErrors`   | Total receive / transmit errors                                 |
| `rxDropped`, `txDropped` | Always `0` (not available)                                      |
| `rxSec`, `txSec`         | Bytes received / transmitted per second since the previous call |
| `ms`                     | Milliseconds since the previous call                            |

`operstate` uses the values of Linux's `/sys/class/net/<iface>/operstate`, on every platform: `"up"`, `"down"`, `"dormant"`, `"lowerlayerdown"`, `"notpresent"`, `"testing"` or `"unknown"`. On Linux, the loopback interface usually reports `"unknown"`.

### `getFileSystemUsage(): Promise<FileSystemUsage>`

Disk I/O summed over all disks, in bytes.

| Property                                          | Description                                                    |
| ------------------------------------------------- | -------------------------------------------------------------- |
| `rIo`, `wIo`, `tIo`                               | Total bytes read / written / both                              |
| `rIoSec?`, `wIoSec?`, `tIoSec?`                   | Bytes read / written / both per second since the previous call |
| `rWaitTime`, `wWaitTime`, `tWaitTime`             | Always `0` (not available)                                     |
| `rWaitPercent?`, `wWaitPercent?`, `tWaitPercent?` | Always `undefined` (not available)                             |
| `ms`                                              | Milliseconds since the previous call                           |

## Supported platforms

| OS            | Targets                                                                                  |
| ------------- | ---------------------------------------------------------------------------------------- |
| Windows       | `x86_64-pc-windows-msvc`, `aarch64-pc-windows-msvc`                                      |
| macOS         | `x86_64-apple-darwin`, `aarch64-apple-darwin`                                            |
| Linux (glibc) | `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`, `armv7-unknown-linux-gnueabihf` |
| Linux (musl)  | `x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl`                                |
| Android       | `aarch64-linux-android`, `armv7-linux-androideabi`                                       |
| FreeBSD       | `x86_64-unknown-freebsd`                                                                 |

CI runs the tests on Node.js 20 and 22 for Windows, macOS and Linux (x86-64 and AArch64, glibc and musl).

## Development

### Requirements

- [Rust](https://www.rust-lang.org/tools/install) 1.95 or later (stable)
- [Node.js](https://nodejs.org/) 20 or later (CI builds with Node.js 24)
- [pnpm](https://pnpm.io/) 10 (the exact version is pinned in `packageManager`, so `corepack enable` sets it up)

### Commands

```bash
pnpm install       # install dependencies
pnpm build         # build the native addon in release mode
pnpm build:debug   # build the native addon in debug mode
pnpm test          # run the tests with Vitest
pnpm lint          # run oxlint
pnpm format        # format JS/TS (Prettier), Rust (rustfmt) and TOML (taplo)
pnpm bench         # compare performance with the systeminformation package
```

`pnpm build` writes `systeminfo.<platform>-<arch>[-<abi>].node` to the project root, and [`index.js`](./index.js) loads it. Run `pnpm build` before `pnpm test` or `pnpm bench`.

Tests are in [`__test__`](./__test__) and benchmarks are in [`benchmark`](./benchmark). The Rust source is [`src/lib.rs`](./src/lib.rs).

## Release

Releases are published to npm by the GitHub Actions workflow ([`.github/workflows/CI.yml`](./.github/workflows/CI.yml)) when a commit is pushed to `main`. The workflow uses [npm trusted publishing](https://docs.npmjs.com/trusted-publishers), so no npm token is stored in the repository, and provenance attestations are generated automatically.

Trusted publishing must be set up on npmjs.com for every package: `@misskey-dev/systeminfo` and each per-platform package (`@misskey-dev/systeminfo-<platform>`). In each package's settings, add a trusted publisher for GitHub Actions with the organization `misskey-dev`, the repository `systeminfo` and the workflow filename `CI.yml`.

1. Bump the version. This also updates the per-platform packages.

   ```bash
   npm version [<newversion> | major | minor | patch | premajor | preminor | prepatch | prerelease [--preid=<prerelease-id>]]
   ```

2. Push the commit to `main`:

   ```bash
   git push
   ```

The workflow builds every target, runs the tests and publishes the packages, depending on the message of the latest commit:

- `1.2.3` (a plain version): published with the `latest` tag
- `1.2.3-beta.0` (a prerelease version): published with the `next` tag
- anything else: nothing is published

> [!WARNING]
> Do not run `npm publish` manually.

## License

[MIT](./LICENSE)
