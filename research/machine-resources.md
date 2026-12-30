# How the host reads the machine's and a farmhand's resources

Researched 2026-12-30 on macOS 27.2 (arm64, 10 logical cores, 32 GiB RAM, one APFS container). Every macOS figure below was measured with a throwaway probe unless it says otherwise. Every Linux fact comes from docs or source and is marked **Unverified**.

## Recommendation

1. **Add no crate. Make `libc` a direct dependency.** It is already in `Cargo.lock` (0.2.191) as a dependency of `tokio` and `rustix`, and it declares every macOS call used below. On Linux, read the text files in `/proc`. Read the disk with `rustix::fs::statvfs`: `rustix` is already a dependency with the `fs` feature.
2. **Do not use `sysinfo` for the farmhands.** It gives no process group id, it does not count the CPU time of children that ended between two readings, and on macOS it reports resident size, not the footprint that Activity Monitor shows. It is a fair fallback for the three machine gauges only, if the dev prefers less code over no new dependency. See [What `sysinfo` gives and lacks](#what-sysinfo-gives-and-lacks).
3. **Find a farmhand's processes by the union of three rules:** the agent's process group, the descendants by parent pid, and every process seen in the tree at an earlier reading that is still alive (same pid and same start time). No single rule is enough. See [Summing a process tree](#summing-a-process-tree).
4. **Compute CPU percent from the difference of two readings, over the poll interval itself** (5 s or 60 s). Keep the last reading in memory. The first reading after a start shows no percent. Count each process's own CPU time plus the time of the children it has reaped, or builds are under-counted.
5. **RAM used on macOS is app memory + wired + compressed**, from `host_statistics64`. On Linux it is `MemTotal - MemAvailable`.
6. **The whole disk is the filesystem that holds the data folder:** `total - free` from `statvfs`. On APFS that is the whole container, which is what the dev means by "the disk". It shows less free space than Finder does, because Finder adds purgeable space. Say so in the detail text.
7. **Never size the worktrees on the 5 s or 60 s tick.** Walk them on a blocking thread when the dev opens the toggle, keep the result, and walk again at most every few minutes or after a run cuts or tears down a worktree.
8. **The ticket's premise about the worktrees is wrong, and the decision should change with it.** The worktrees are not under the data folder. They are at `<clone>/.claude/worktrees/<name>`, in each project's clone (`src/runs.rs`, `const WORKTREES`, and `docs/spec.md`, "Factory worktrees live in the project's clone"). So the share is a sum over the projects' clones, and a clone can be on another filesystem than the data folder. Then its worktrees are not a share of the gauge's disk at all.

## Reading, how, cost

Cost is the mean time of one call in a release build, on a machine under heavy load (load average over 30) with about 1,040 processes.

| Reading | How on macOS (measured) | Cost on macOS | How on Linux (**Unverified**) |
| --- | --- | --- | --- |
| Machine CPU | `host_statistics(HOST_CPU_LOAD_INFO)`: ticks for user, system, idle, nice. Two readings. | 0.5 µs | First line of `/proc/stat` |
| Machine RAM | `host_statistics64(HOST_VM_INFO64)` and `sysctl hw.memsize` | 1.0 µs | `/proc/meminfo`: `MemTotal`, `MemAvailable` |
| Swap | `sysctlbyname("vm.swapusage")` into `xsw_usage` | 0.5 µs | `/proc/meminfo`: `SwapTotal`, `SwapFree` |
| Whole disk | `statfs` or `statvfs` on the data folder | 0.8 µs | `statvfs` on the data folder |
| Disk, Finder's figure | `CFURLCopyResourcePropertyForKey` with `kCFURLVolumeAvailableCapacityForImportantUsageKey` | 14 ms | Not applicable |
| Process table (pid, parent, group, start time) | `proc_listallpids`, then `proc_pidinfo(PROC_PIDTBSDINFO)` for each pid | 0.44 ms for all | List `/proc`, read `/proc/<pid>/stat` |
| CPU time and RAM of one process | `proc_pid_rusage(RUSAGE_INFO_V4)` | 0.4 µs each, 2.6 ms for all 819 readable | Same `/proc/<pid>/stat` line, `/proc/<pid>/statm` |
| The same through `ps` | `ps -A -o pid=,ppid=,pgid=,sess=,rss=,%cpu=,time=` | 26 ms | Same command, other meaning of `time` |
| The same through `sysinfo` | `refresh_processes_specifics(All, cpu + memory)` | 10 to 12 ms | Same call |
| `top` | `top -l 1 -n 0` | 880 ms | Not measured |
| Worktrees' share | Walk the folder tree, sum allocated blocks | 1.6 to 2.0 s for 93,000 entries (10.5 GiB), warm cache. `du -sk`: 0.9 s | Same walk |

One whole reading with direct calls costs about 3 ms when it reads every process, and well under 1 ms when it reads the process table and then only the farmhands' processes. At one reading every 5 s that is under 0.1 % of one core. The direct calls beat `ps` by a factor of ten and `top` by a factor of 300, but `ps` at 26 ms every 5 s would also be affordable.

## Candidates

### Already in the repository

- `src/processes.rs` lists processes for the kill rule by running `ps -A -o pid= -o ppid=` and walking parent pids (`with_descendants`). It also kills the agent's process group.
- `Cargo.toml` has `rustix` 1.1.6 with the feature `fs`. That gives `rustix::fs::statvfs` and `statfs` with no change. The feature `process` would add `getpgid`, which is not needed when the process table already carries the group.
- `libc` 0.2.191 is in `Cargo.lock` but is not a direct dependency. It declares `host_statistics`, `host_statistics64`, `vm_statistics64`, `xsw_usage`, `proc_listallpids`, `proc_listpgrppids`, `proc_pidinfo`, `proc_bsdinfo`, `proc_pid_rusage`, `rusage_info_v4`, `mach_timebase_info`, `statfs` and `getattrlist` for Apple targets (checked in its source, `src/unix/bsd/apple/mod.rs`, and by compiling the probe).

### What `sysinfo` gives and lacks

`sysinfo` 0.40.5 ([docs](https://docs.rs/sysinfo/0.40.5/sysinfo/), [source](https://github.com/GuillaumeGomez/sysinfo)). Facts from its source and from the probe:

- Machine CPU: `refresh_cpu_usage` twice, then `global_cpu_usage`, 0 to 100 for the whole machine. It read 48.8 % where the direct call read 46.4 % a few seconds earlier. `MINIMUM_CPU_UPDATE_INTERVAL` is 200 ms on macOS and Linux.
- RAM on macOS: `used_memory` is `(internal - purgeable + wired + compressor) * page size`, the same formula as recommended here (`src/unix/apple/system.rs`). On Linux `used_memory` is `MemTotal - MemAvailable` (`src/unix/linux/system.rs`).
- Disk on macOS: `available_space` prefers the important-usage capacity, so it matches Finder (67.59 GiB here, where `statfs` says 53.89 GiB). Listing the disks cost 18 ms. On Linux it calls `statvfs`.
- Process: `cpu_usage` is a percent of one core and can pass 100. `memory` is the resident size (`pti_resident_size` on macOS). `parent` and `session_id` exist.
- **It has no process group id.** `group_id` is the user's group.
- **It does not count reaped children.** For a shell that ran three one-second jobs in a row, `accumulated_cpu_time` said 4 ms while the kernel's counter for reaped children said 2,859 ms.
- It adds about 8 crates to a macOS build (`objc2`, `objc2-core-foundation`, `objc2-io-kit` and others) and 31 entries to the lock file, most of them for Windows. `default-features = false, features = ["system", "disk"]` trims that.

### Other crates

- `libproc` 0.15.0 wraps `proc_pidinfo` and `proc_pid_rusage` safely. Not tried. It saves about 60 lines of `unsafe` and costs a dependency. **Unverified.**
- `mach2` 0.8.1 has the Mach types. Not needed: `libc` has the few that are used.

## Summing a process tree

The agent starts in its own process group (`.process_group(0)` in `src/agent.rs`), so its pid is the group id. That does not start a new session, so the session id is the factory's and tells nothing.

The probe started a shell in its own group with four children that each burned one core:

| Child | Found by process group | Found by parent pid walk |
| --- | --- | --- |
| A: plain child | Yes | Yes |
| B: child that made its own group | No | Yes |
| C: orphan (its parent ended), same group | Yes | No |
| D: orphan that made its own group | No | No |

Over 2 s the group rule saw 167 % of a core, the parent walk 168 %, the union 251 %, and the truth was about 335 %.

- Use the union of both rules. `proc_listpgrppids(pgid)` returned the same pids as a filter of the table by group, so one pass over the table is enough.
- Case D is the common one, not a rare one. The comment in `src/processes.rs` says that the Bash tool runs each command in a group of its own. So a dev server that the agent starts in the background becomes an orphan in its own group as soon as its shell ends.
- A third rule catches most of case D: remember each process that was once in the tree, by pid and start time, and keep it while it lives. It only misses a process that left the tree between two readings before it was ever seen. At the 60 s rate that is likely, so keep the 5 s rate for the membership pass whenever a farmhand works. The pass costs 0.44 ms.
- A reused pid is told apart by its start time (`pbi_start_tvsec` on macOS, field 22 of `/proc/<pid>/stat` on Linux), as the kill rule already does with `ps -o lstart=`.
- Only the user's own processes can be read: `PROC_PIDTBSDINFO` answered for 819 of 1,043 pids. Farmhands run as the same user, so this is no limit.
- The kill rule in `src/processes.rs` has the same gap for cases C and D at kill time. That is outside this ticket.
- Linux cgroups (v2) would catch every case: `cgroup.procs` lists the members, `cpu.stat` and `memory.current` give the sums ([kernel doc](https://docs.kernel.org/admin-guide/cgroup-v2.html)). They do not come for free. The factory would need a delegated cgroup with write access, which in practice means a systemd user scope for each agent. macOS has nothing like it. **Unverified**, and not recommended for v1.

## CPU percent

- A percent needs two readings. With a poll every 5 s, use the two last polls. No extra sleep and no extra call. At the 60 s rate the number is the mean of the last minute, which is fine for an idle view. When the details open, the first number comes after one 5 s interval, or sooner if the host takes an extra reading at once and another after 1 s.
- Machine: `busy = 1 - idle ticks / all ticks` between two readings. The ticks are summed over all cores, so the result is 0 to 100 % of the whole machine. The machine counted 996 ticks in one second for 10 cores, so one tick is 10 ms and a 200 ms interval would be too coarse. 1 s or more is fine.
- Farmhand: `(CPU time now - CPU time before) / wall time between`. That is a percent of one core, as `top` and Activity Monitor show it, and it can pass 100. Divide by the number of logical cores (`hw.logicalcpu`) for a share of the machine, which is the unit of the gauge. Pick one unit for the view. A share of the machine lets the farmhands add up to no more than the gauge.
- **On Apple silicon the times of `proc_pid_rusage` are in Mach time units, not nanoseconds.** Multiply by `numer / denom` from `mach_timebase_info`, which is 125/3 on this machine. With that factor the probe's figures matched `ps` (84 % against 83 to 86 %). Apple's header gives no unit ([`bsd/sys/resource.h`](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/sys/resource.h)).
- **Count reaped children.** A build starts many compilers that live for less than 5 s. Their CPU time is never seen in a per-process difference. The kernel adds a child's time to its parent when the parent reaps it: `ri_child_user_time + ri_child_system_time` on macOS (measured: 2,859 ms for three one-second jobs), `cutime + cstime` on Linux (fields 16 and 17, **Unverified**). So sum `own time + reaped children's time` over the tree, and take the difference of that sum. When a process leaves the tree, its last value has to stay in the sum, or the difference goes negative: clamp at zero.
- `ps -o %cpu` on macOS is "a decaying average over up to a minute" (`man ps`), not the last interval. Do not use it for the number.

## RAM

### macOS, the whole machine

`host_statistics64` gives page counts. The page is 16,384 bytes on Apple silicon: read it, do not assume 4,096.

| Figure | Formula | Here |
| --- | --- | --- |
| App memory | `internal_page_count - purgeable_count` | 8.14 GiB |
| Wired | `wire_count` | 6.13 GiB |
| Compressed | `compressor_page_count` (the RAM that the compressor occupies) | 12.43 GiB |
| **Memory used** | app + wired + compressed | **26.70 GiB** of 32 |
| Cached files | `external_page_count + purgeable_count` | 4.01 GiB |
| Free | `free_count` | 0.92 GiB |

- Activity Monitor lists Memory Used with the parts App Memory, Wired Memory and Compressed, and lists Cached Files apart from it ([Apple, View memory usage in Activity Monitor](https://support.apple.com/guide/activity-monitor/view-memory-usage-actmntr1004/mac)). Apple does not publish the formula. The one above is what `sysinfo` uses. It was not compared with the Activity Monitor window. **Unverified.**
- `top` says "PhysMem: 31G used", which is total minus free pages. It counts cached files and inactive pages as used, so it is always near 100 % and is the wrong figure for a gauge.
- `vm_stat` prints the same counters as `host_statistics64`.
- Swap: `vm.swapusage` gave 18.51 GiB used of 19.00 GiB, the same as `sysctl vm.swapusage`. macOS grows the swap total on demand, so "used of total" is near full by design. Show the used bytes, not a percent.
- A percent of RAM says less on macOS than on Linux, since the system compresses before it swaps. `kern.memorystatus_level` (43 here, the figure that `memory_pressure` prints as "free percentage") is a cheap extra signal. Optional, and not needed for the gauge.

### macOS, one farmhand

- Use `ri_phys_footprint` from `proc_pid_rusage`. `man top` defines its MEM column as "Physical memory footprint of the process". It counts compressed and swapped pages of the process and leaves out shared library pages, so the sum over a tree means something.
- `ri_resident_size` is what `ps -o rss` prints (3,392 KiB in both for the test process, where the footprint was 1,440 KiB). A sum of resident sizes counts shared pages once for each process.

### Linux (**Unverified**)

- Machine: `used = MemTotal - MemAvailable`. `MemAvailable` is "an estimate of how much memory is available for starting new applications, without swapping", since Linux 3.14 ([proc_meminfo(5)](https://man7.org/linux/man-pages/man5/proc_meminfo.5.html)). Values are in KiB.
- Swap: `SwapTotal - SwapFree`, same file.
- Farmhand: resident pages from `/proc/<pid>/statm` times the page size. The man page calls the `rss` field of `stat` inaccurate and points to `statm` ([proc_pid_stat(5)](https://man7.org/linux/man-pages/man5/proc_pid_stat.5.html)). It counts shared pages once for each process. `Pss` from `/proc/<pid>/smaps_rollup` would not, but costs more.
- CPU: the `cpu` line of `/proc/stat` has user, nice, system, idle, iowait, irq, softirq, steal, guest, guest_nice in units of `USER_HZ` ([proc_stat(5)](https://man7.org/linux/man-pages/man5/proc_stat.5.html)). Count idle + iowait as idle.
- Process: `/proc/<pid>/stat` has ppid (4), pgrp (5), session (6), utime (14), stime (15), cutime (16), cstime (17), starttime (22), in clock ticks: divide by `sysconf(_SC_CLK_TCK)`. The name in field 2 is in parentheses and can hold spaces and parentheses, so split after the last `)`.

## Disk

### APFS: container and volume

All volumes of a container share its free space. This Mac has one container of 460.43 GiB with the volumes System, Data, Preboot, Recovery and VM.

| Source | Total | Free or available | Used |
| --- | --- | --- | --- |
| `statfs` on the Data volume | 460.43 GiB | 53.89 GiB | 406.5 GiB (total - free) |
| `getattrlist` `ATTR_VOL_SIZE`, `SPACEFREE`, `SPACEAVAIL`, `SPACEUSED` | 460.43 GiB | 53.89 GiB | 364.12 GiB, this volume only |
| `df -k` on the Data volume | 460.43 GiB | 53.9 GiB | 363.9 GiB, this volume only |
| `diskutil apfs list` | 460.43 GiB | 54.1 GiB not allocated | 406.3 GiB by all volumes |
| CFURL `VolumeAvailableCapacityKey` | 460.43 GiB | 53.89 GiB | |
| CFURL `...ForImportantUsageKey` (Finder) | | 67.60 GiB | |
| CFURL `...ForOpportunisticUsageKey` | | 44.74 GiB | |

- `statfs` reports the container's size and the container's free space, from any volume. So `total - free` is the use of the whole disk: the data volume, the system, the swap files on the VM volume (about 19 GiB here) and local snapshots. That fits a gauge named Disk.
- The used figure of `df` and of `ATTR_VOL_SPACEUSED` is one volume's. `used + available` is then less than the total, which is why `df` prints 88 % where `used / total` is 79 %. Do not mix the two.
- `getattrlist` with `ATTR_VOL_SPACEAVAIL` returns the same available bytes as `statfs`. It adds nothing but the per-volume used figure.
- **Finder shows more free space than `statfs`.** Finder's figure is the important-usage capacity, which adds space that the system can purge on demand (caches, local snapshots, cloud files that can be evicted). Here that is 13.7 GiB more. The key is in Foundation and CoreFoundation since macOS 10.13 ([Apple](https://developer.apple.com/documentation/foundation/urlresourcekey/volumeavailablecapacityforimportantusagekey): "the volume's available capacity in bytes for storing important resources"). The CoreFoundation call works from Rust with five `extern "C"` lines and no crate, but costs 14 ms. That purgeable space is the difference is Apple's naming and common knowledge: the page reached here does not spell it out. **Unverified.**
- Recommended: the gauge shows `total - free` from `statvfs`. It is the cautious figure, costs 1 µs and is the same call on Linux. If the dev wants Finder's number, add the CoreFoundation call for the "available" line only, and read it at the 60 s rate.

### Linux (**Unverified**)

`statvfs` on the data folder: total is `f_blocks * f_frsize`, used is `(f_blocks - f_bfree) * f_frsize`, and what a normal user can still write is `f_bavail * f_frsize`. On ext4 `f_bfree` and `f_bavail` differ by the blocks reserved for root. On btrfs and ZFS the figures are estimates.

### The worktrees' share

- Worktrees are at `<clone>/.claude/worktrees/<name>` for each project. Sum over the projects. Compare the device of each clone (`st_dev`) with the data folder's: a clone on another filesystem is not part of the gauge's disk.
- A walk with `read_dir` and `symlink_metadata`, summing `st_blocks * 512`, took 1.6 to 2.0 s for this repository's checkout: 93,000 entries and 10.5 GiB, with one `target` folder (3.5 GiB), one `node_modules` (273 MiB) and six worktrees. That is with a warm cache on a loaded machine. `du -sk` took 0.9 s on the same tree and agreed within 2.5 %. A cold cache is slower: not measured. **Unverified.**
- So ten worktrees with their own `node_modules` and `target` can take ten seconds or more. The walk must run on a blocking thread (`spawn_blocking`), never on the tick, and its result must be kept.
- Hard links: count each inode once, by `(st_dev, st_ino)`, when `st_nlink > 1`. Cargo makes many: 1,523 in one `target` folder. `du` does the same.
- Clones (`clonefile`, `cp -c`): the walk and `du` count a clone at full size. A 200 MiB file plus its clone read as 401 MiB, while the free space fell by 200 MiB only. So the share can overstate, and can in theory pass the disk's use. `git worktree add` writes plain files, not clones, so this matters only when a worktree setup script clones `node_modules` or `target`. Name it in the detail text ("size on disk, clones counted in full").
- A cheaper way was not found. `getattrlist` with `ATTR_DIR_ALLOCSIZE` returned 0 for every folder tried, so APFS keeps no folder size by default. APFS can keep one for chosen folders (the mode that Finder uses for some system folders), but there is no public call to turn it on. **Unverified.** `getattrlistbulk` reads a folder's entries and sizes in one call and may halve the walk time. Not measured. **Unverified.**
- Skipping `node_modules` and `target` would make the walk fast and the number wrong: they are most of the share.

## Sources

- `sysinfo` 0.40.5: [docs.rs](https://docs.rs/sysinfo/0.40.5/sysinfo/), source files `src/unix/apple/system.rs`, `src/unix/apple/disk.rs`, `src/unix/apple/macos/process.rs`, `src/unix/linux/system.rs`.
- XNU: [`bsd/sys/resource.h`](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/sys/resource.h) (`rusage_info_v4`), [`bsd/sys/proc_info.h`](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/sys/proc_info.h) (`proc_bsdinfo`), [`osfmk/mach/vm_statistics.h`](https://github.com/apple-oss-distributions/xnu/blob/main/osfmk/mach/vm_statistics.h) (`vm_statistics64`), [memorystatus notes](https://github.com/apple-oss-distributions/xnu/blob/main/doc/vm/memorystatus_notify.md).
- Apple: [View memory usage in Activity Monitor](https://support.apple.com/guide/activity-monitor/view-memory-usage-actmntr1004/mac), [volumeAvailableCapacityForImportantUsageKey](https://developer.apple.com/documentation/foundation/urlresourcekey/volumeavailablecapacityforimportantusagekey).
- macOS manual pages on the test machine: `ps(1)`, `top(1)`.
- Linux: [proc_stat(5)](https://man7.org/linux/man-pages/man5/proc_stat.5.html), [proc_meminfo(5)](https://man7.org/linux/man-pages/man5/proc_meminfo.5.html), [proc_pid_stat(5)](https://man7.org/linux/man-pages/man5/proc_pid_stat.5.html), [cgroup v2](https://docs.kernel.org/admin-guide/cgroup-v2.html).
- This repository: `Cargo.toml`, `Cargo.lock`, `src/processes.rs`, `src/agent.rs`, `src/runs.rs`, `docs/spec.md`.

## Unverified

1. Every Linux fact: the `/proc` files and field numbers were read from the man pages, and nothing was run on Linux. That includes `cutime + cstime` for reaped children, `statm` for resident size, and `statvfs` on ext4, btrfs and ZFS.
2. That "app memory + wired + compressed" equals the Memory Used figure of the Activity Monitor window. Apple names the parts but not the formula, and the window was not read.
3. That the gap between Finder's free space and `statfs` is purgeable space. Measured as a gap of 13.7 GiB. Apple's page for the key does not explain it.
4. That the times of `proc_pid_rusage` are in Mach time units on every Mac. Measured on one arm64 Mac. On Intel the factor is 1/1, so the same code is right there, but it was not run.
5. `ri_phys_footprint` as the figure of Activity Monitor's Memory column. `man top` says so for `top`. The Activity Monitor window was not read.
6. The cost of a folder walk with a cold cache, and with more than 100,000 entries.
7. `getattrlistbulk` as a faster walk, and APFS's kept folder sizes as a free one.
8. The `libproc` crate: not tried.
9. Linux cgroups for a farmhand's sum: read in the kernel doc only.
10. Costs on Linux: none measured.
11. That the Bash tool runs each command in its own process group. Taken from the comment in `src/processes.rs`, not tested here.
