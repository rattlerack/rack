//! The seccomp filter bubblewrap installs for the sandboxed command (S05). It keeps the command
//! from making a user namespace of its own, in which it would regain the capabilities bubblewrap
//! drops and could mount the cgroup tree to raise its own limits. Every other system call is
//! allowed:
//!
//! - on x86-64, unshare and clone fail with EPERM when their flags ask for a user namespace, and
//!   clone3, whose flags a filter cannot read, fails with ENOSYS, so that the C library uses
//!   clone instead;
//! - a system call of another ABI (i386 or x32) fails with EPERM.
//!
//! bubblewrap's own --disable-userns would do the first, but it writes
//! /proc/sys/user/max_user_namespaces, which a container host keeps read-only.

// Classic BPF and seccomp constants (linux/filter.h, linux/seccomp.h, linux/audit.h), and the
// x86-64 system call numbers.
const BPF_LOAD_WORD: u16 = 0x20; // BPF_LD | BPF_W | BPF_ABS
const BPF_JUMP_EQ: u16 = 0x15; // BPF_JMP | BPF_JEQ | BPF_K
const BPF_JUMP_GE: u16 = 0x35; // BPF_JMP | BPF_JGE | BPF_K
const BPF_JUMP_SET: u16 = 0x45; // BPF_JMP | BPF_JSET | BPF_K
const BPF_RETURN: u16 = 0x06; // BPF_RET | BPF_K

const SECCOMP_ALLOW: u32 = 0x7fff_0000;
const SECCOMP_ERRNO: u32 = 0x0005_0000;
const ERRNO_EPERM: u32 = 1;
const ERRNO_ENOSYS: u32 = 38;

const AUDIT_ARCH_X86_64: u32 = 0xc000_003e;
const X32_SYSCALL_BIT: u32 = 0x4000_0000;
const CLONE_NEWUSER: u32 = 0x1000_0000;

const SYS_CLONE: u32 = 56;
const SYS_UNSHARE: u32 = 272;
const SYS_CLONE3: u32 = 435;

// Offsets in struct seccomp_data: nr, arch, and the low word of args[0].
const DATA_NR: u32 = 0;
const DATA_ARCH: u32 = 4;
const DATA_ARG0_LOW: u32 = 16;

/// The filter, as the array of struct sock_filter that bubblewrap's --seccomp reads. A jump's
/// target is the next instruction plus its offset.
pub fn user_namespace_filter() -> Vec<u8> {
    let program: [(u16, u8, u8, u32); 14] = [
        /* 0 */ (BPF_LOAD_WORD, 0, 0, DATA_ARCH),
        /* 1 */ (BPF_JUMP_EQ, 1, 0, AUDIT_ARCH_X86_64), // x86-64: on to 3
        /* 2 */ (BPF_RETURN, 0, 0, SECCOMP_ERRNO | ERRNO_EPERM),
        /* 3 */ (BPF_LOAD_WORD, 0, 0, DATA_NR),
        /* 4 */ (BPF_JUMP_GE, 8, 0, X32_SYSCALL_BIT), // x32: 13
        /* 5 */ (BPF_JUMP_EQ, 6, 0, SYS_CLONE3), // 12
        /* 6 */ (BPF_JUMP_EQ, 2, 0, SYS_UNSHARE), // 9
        /* 7 */ (BPF_JUMP_EQ, 1, 0, SYS_CLONE), // 9
        /* 8 */ (BPF_RETURN, 0, 0, SECCOMP_ALLOW),
        /* 9 */ (BPF_LOAD_WORD, 0, 0, DATA_ARG0_LOW),
        /* 10 */ (BPF_JUMP_SET, 2, 0, CLONE_NEWUSER), // 13
        /* 11 */ (BPF_RETURN, 0, 0, SECCOMP_ALLOW),
        /* 12 */ (BPF_RETURN, 0, 0, SECCOMP_ERRNO | ERRNO_ENOSYS),
        /* 13 */ (BPF_RETURN, 0, 0, SECCOMP_ERRNO | ERRNO_EPERM),
    ];
    let mut out = Vec::with_capacity(8 * program.len());
    for (code, jt, jf, k) in program {
        out.extend_from_slice(&code.to_le_bytes());
        out.push(jt);
        out.push(jf);
        out.extend_from_slice(&k.to_le_bytes());
    }
    out
}
