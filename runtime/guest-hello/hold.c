/* Minimal long-running aarch64 guest for testing stop/cancel through tawcroot. */
struct timespec {
    long tv_sec;
    long tv_nsec;
};

static long syscall3(long n, long a, long b, long c) {
    register long x8 __asm__("x8") = n;
    register long x0 __asm__("x0") = a;
    register long x1 __asm__("x1") = b;
    register long x2 __asm__("x2") = c;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x1), "r"(x2), "r"(x8) : "memory");
    return x0;
}

__attribute__((noreturn)) void _start(void) {
    static const char msg[] = "guest hold started: tawcroot is running\n";
    syscall3(64, 1, (long)msg, (long)(sizeof(msg) - 1)); /* write */
    static struct timespec ts = {1, 0};
    for (;;) {
        syscall3(101, (long)&ts, 0, 0); /* nanosleep */
    }
    __builtin_unreachable();
}
