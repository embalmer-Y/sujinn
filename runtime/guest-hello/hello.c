/* Minimal static aarch64 guest used to verify tawcroot process startup.
 * Raw Linux syscalls only; no libc, so it can run in a rootfs with one file. */
typedef unsigned long usize;

static long syscall3(long n, long a, long b, long c) {
    register long x8 __asm__("x8") = n;
    register long x0 __asm__("x0") = a;
    register long x1 __asm__("x1") = b;
    register long x2 __asm__("x2") = c;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x1), "r"(x2), "r"(x8) : "memory");
    return x0;
}

__attribute__((noreturn)) void _start(void) {
    static const char msg[] = "guest boot ok: tawcroot works\n";
    syscall3(64, 1, (long)msg, (long)(sizeof(msg) - 1)); /* write */
    syscall3(94, 0, 0, 0);                               /* exit_group */
    __builtin_unreachable();
}
