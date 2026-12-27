// Copyright (c) 2021-2025 ByteDance Inc.
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all
// copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.
//

// Created by Kelun Cai (caikelun@bytedance.com) on 2021-04-11.

// version 1.0.5

#include "bytesig.h"

#include <dlfcn.h>
#include <errno.h>
#include <limits.h>
#include <pthread.h>
#include <setjmp.h>
#include <signal.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdlib.h>
#include <string.h>
#include <sys/syscall.h>
#include <unistd.h>

#include "sh_config.h"

#define BYTESIG_DEBUG 0

#if BYTESIG_DEBUG
#include <android/log.h>
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wgnu-zero-variadic-macro-arguments"
#define BYTESIG_LOG(fmt, ...) __android_log_print(ANDROID_LOG_INFO, "bytesig_tag", fmt, ##__VA_ARGS__)
#pragma clang diagnostic pop
#else
#define BYTESIG_LOG(fmt, ...)
#endif

#if defined(__ANDROID__)
#define BYTESIG_LIBC "libc.so"
#elif defined(__APPLE__)
#define BYTESIG_LIBC "/usr/lib/libSystem.B.dylib"
#else
#define BYTESIG_LIBC "libc.so.6"
#endif

typedef enum {
  BYTESIG_STATUS_UNAVAILABLE = 0,
  BYTESIG_STATUS_SIG32 = 1,  // use sigset_t
  BYTESIG_STATUS_SIG64 = 2   // use sigset64_t
} bytesig_status_t;
static bytesig_status_t bytesig_status = BYTESIG_STATUS_UNAVAILABLE;

#ifdef __ANDROID__
extern __attribute((weak)) int sigfillset64(sigset64_t *);
extern __attribute((weak)) int sigemptyset64(sigset64_t *);
extern __attribute((weak)) int sigaddset64(sigset64_t *, int);
extern __attribute((weak)) int sigismember64(const sigset64_t *, int);

typedef int (*bytesig_sigaction64_t)(int, const struct sigaction64 *, struct sigaction64 *);
typedef int (*bytesig_sigprocmask64_t)(int, const sigset64_t *, sigset64_t *);
#endif
typedef int (*bytesig_sigaction_t)(int, const struct sigaction *, struct sigaction *);
typedef int (*bytesig_sigprocmask_t)(int, const sigset_t *, sigset_t *);

static void *bytesig_sigaction;    // point to libc's sigaction64() or libc's sigaction()
static void *bytesig_sigprocmask;  // point to libc's sigprocmask() or libc's sigprocmask64()

static pthread_once_t bytesig_once = PTHREAD_ONCE_INIT;

static void bytesig_load(void) {
  void *libc = dlopen(BYTESIG_LIBC, RTLD_LOCAL | RTLD_LAZY);
  if (__predict_false(NULL == libc)) return;

#ifdef __ANDROID__
  if (__predict_true(NULL != sigfillset64 && NULL != sigemptyset64 && NULL != sigaddset64 &&
                     NULL != sigismember64)) {
    if (__predict_true(NULL != (bytesig_sigaction = dlsym(libc, "sigaction64")) &&
                       NULL != (bytesig_sigprocmask = dlsym(libc, "sigprocmask64")))) {
      bytesig_status = BYTESIG_STATUS_SIG64;
      goto end;
    }
  }
#endif

  if (__predict_true(NULL != (bytesig_sigaction = dlsym(libc, "sigaction")) &&
                     NULL != (bytesig_sigprocmask = dlsym(libc, "sigprocmask")))) {
    bytesig_status = BYTESIG_STATUS_SIG32;
  }

#ifdef __ANDROID__
end:
#endif
  dlclose(libc);
}

__attribute__((constructor(101))) static void bytesig_ctor(void) {
  pthread_once(&bytesig_once, bytesig_load);
}

#define BYTESIG_PROTECTED_THREADS_MAX 256

#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wpadded"
typedef struct {
  pid_t tids[BYTESIG_PROTECTED_THREADS_MAX];         // atomic
  sigjmp_buf *jbufs[BYTESIG_PROTECTED_THREADS_MAX];  // atomic
  union {
#ifdef __ANDROID__
    struct sigaction64 prev_action64;
#endif
    struct sigaction prev_action;
  };
} bytesig_signal_t;
#pragma clang diagnostic pop

// array index is signal number, corresponds to signals 1 to 31, except 9 and 19
#ifdef __APPLE__
#define BYTESIG_SIG_MAX NSIG
#else
#define BYTESIG_SIG_MAX __SIGRTMIN
#endif
static bytesig_signal_t *bytesig_signal_array[BYTESIG_SIG_MAX];

#ifdef __ANDROID__
static void bytesig_sigorset64(sigset64_t *dest, sigset64_t *left, sigset64_t *right) {
  sigemptyset64(dest);
  for (size_t i = 1; i < sizeof(sigset64_t) * CHAR_BIT; i++)
    if (sigismember64(left, (int)i) == 1 || sigismember64(right, (int)i) == 1) sigaddset64(dest, (int)i);
}
#endif

static void bytesig_sigorset(sigset_t *dest, sigset_t *left, sigset_t *right) {
  sigemptyset(dest);
  for (size_t i = 1; i < sizeof(sigset_t) * CHAR_BIT; i++)
    if (sigismember(left, (int)i) == 1 || sigismember(right, (int)i) == 1) sigaddset(dest, (int)i);
}

__attribute__((noinline)) static void bytesig_handler_internal(int signum, siginfo_t *siginfo,
                                                               void *context) {
  bytesig_signal_t *sig = bytesig_signal_array[signum];

  // check protect info & do siglongjmp
  BYTESIG_TID_INIT(tid);
  for (size_t i = 0; i < BYTESIG_PROTECTED_THREADS_MAX; i++) {
    if (__predict_false(tid == __atomic_load_n(&sig->tids[i], __ATOMIC_ACQUIRE))) {
      BYTESIG_LOG("siglongjmp signal %d (code %d) at %zu", signum, siginfo->si_code, i);

      unsigned int ret_signum = (((unsigned int)signum & 0xFFU) << 16U);
      unsigned int ret_code = 0U;
      if (siginfo->si_code > 0)
        ret_code = (((unsigned int)(siginfo->si_code) & 0xFFU) << 8U);
      else if (siginfo->si_code < 0)
        ret_code = (unsigned int)(-(siginfo->si_code)) & 0xFFU;
      int ret_val = (int)(ret_signum | ret_code);

      siglongjmp(*(__atomic_load_n(&sig->jbufs[i], __ATOMIC_RELAXED)), ret_val);
    }
  }

#define SET_THREAD_SIGNAL_MASK(suffix)                                                       \
  do {                                                                                       \
    sigset##suffix##_t prev_mask;                                                            \
    bytesig_sigorset##suffix(&prev_mask, &(((ucontext_t *)context)->uc_sigmask##suffix),     \
                             &(sig->prev_action##suffix.sa_mask));                           \
    if (0 == ((unsigned int)(sig->prev_action##suffix.sa_flags) & (unsigned int)SA_NODEFER)) \
      sigaddset##suffix(&prev_mask, signum);                                                 \
    sigaddset##suffix(&prev_mask, SIGPIPE);                                                  \
    sigaddset##suffix(&prev_mask, SIGUSR1);                                                  \
    sigaddset##suffix(&prev_mask, SIGQUIT);                                                  \
    ((bytesig_sigprocmask##suffix##_t)bytesig_sigprocmask)(SIG_SETMASK, &prev_mask, NULL);   \
  } while (0)

  // set thread signal mask
#ifdef __ANDROID__
  if (BYTESIG_STATUS_SIG64 == bytesig_status) {
    SET_THREAD_SIGNAL_MASK(64);
    return;
  }
#endif
  SET_THREAD_SIGNAL_MASK();
}

// A fault runs its instruction again on return and crashes with the real address, so only a
// signal sent by kill() or raise() has to be raised again.
static bool bytesig_is_sent(const siginfo_t *siginfo) {
#ifdef __APPLE__
  // macOS reports kill() and raise() with SEGV_ACCERR and no sender pid, like a real fault.
  (void)siginfo;
  return true;
#else
  return siginfo->si_code <= 0;
#endif
}

// https://llvm.org/docs/CodeGenerator.html#tail-call-optimization
// https://clang.llvm.org/docs/AttributeReference.html#disable-tail-calls
//__attribute__((disable_tail_calls))
static void bytesig_handler(int signum, siginfo_t *siginfo, void *context) {
  bytesig_handler_internal(signum, siginfo, context);

#define CALL_PREVIOUS_SIGNAL_HANDLER(suffix)                                               \
  do {                                                                                     \
    if (SIG_IGN == sig->prev_action##suffix.sa_handler) break;                             \
    if (SIG_DFL == sig->prev_action##suffix.sa_handler) {                                  \
      /* Darwin can report SA_SIGINFO with a default disposition. */                       \
      if (SIGSEGV == signum || SIGBUS == signum) {                                         \
        struct sigaction##suffix default_action = {0};                                     \
        default_action.sa_handler = SIG_DFL;                                               \
        ((bytesig_sigaction##suffix##_t)bytesig_sigaction)(signum, &default_action, NULL); \
        if (bytesig_is_sent(siginfo)) raise(signum);                                       \
      }                                                                                    \
    } else if (sig->prev_action##suffix.sa_flags & SA_SIGINFO) {                           \
      sig->prev_action##suffix.sa_sigaction(signum, siginfo, context);                     \
    } else {                                                                               \
      sig->prev_action##suffix.sa_handler(signum);                                         \
    }                                                                                      \
  } while (0)

  // call previous signal handler
  bytesig_signal_t *sig = bytesig_signal_array[signum];
#ifdef __ANDROID__
  if (BYTESIG_STATUS_SIG64 == bytesig_status) {
    CALL_PREVIOUS_SIGNAL_HANDLER(64);
    return;
  }
#endif
  CALL_PREVIOUS_SIGNAL_HANDLER();
}

int bytesig_init(int signum) {
  if (__predict_false(signum <= 0 || signum >= BYTESIG_SIG_MAX || signum == SIGKILL || signum == SIGSTOP))
    return -1;
  pthread_once(&bytesig_once, bytesig_load);
  if (__predict_false(BYTESIG_STATUS_UNAVAILABLE == bytesig_status)) return -1;
  if (__predict_false(NULL != bytesig_signal_array[signum])) return -1;

  static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
  pthread_mutex_lock(&lock);
  int ret = -1;
  if (__predict_false(NULL != bytesig_signal_array[signum])) goto end;

  bytesig_signal_t *sig = calloc(1, sizeof(bytesig_signal_t));
  if (__predict_false(NULL == sig)) goto end;

#ifdef __APPLE__
#define SA_EXPOSE_TAGBITS 0
#else
#define SA_EXPOSE_TAGBITS 0x00000800
#endif

#define REGISTER_SIGNAL_HANDLER(suffix)                                          \
  do {                                                                           \
    struct sigaction##suffix act;                                                \
    memset(&act, 0, sizeof(struct sigaction##suffix));                           \
    sigfillset##suffix(&act.sa_mask);                                            \
    act.sa_sigaction = bytesig_handler;                                          \
    act.sa_flags = SA_SIGINFO | SA_ONSTACK | SA_RESTART | SA_EXPOSE_TAGBITS;     \
    if (__predict_false(0 != ((bytesig_sigaction##suffix##_t)bytesig_sigaction)( \
                                 signum, &act, &sig->prev_action##suffix))) {    \
      free(sig);                                                                 \
      goto end;                                                                  \
    }                                                                            \
  } while (0)

  // register the signal handler, we start off with all signals blocked
#ifdef __ANDROID__
  if (BYTESIG_STATUS_SIG64 == bytesig_status)
    REGISTER_SIGNAL_HANDLER(64);
  else
#endif
    REGISTER_SIGNAL_HANDLER();

  bytesig_signal_array[signum] = sig;
  ret = 0;  // OK

end:
  pthread_mutex_unlock(&lock);
  return ret;
}

void bytesig_protect(pid_t tid, sigjmp_buf *jbuf, const int signums[], size_t signums_cnt) {
  for (size_t i = 0; i < signums_cnt; i++) {
    int signum = signums[i];
    if (__predict_false(signum <= 0 || signum >= BYTESIG_SIG_MAX || signum == SIGKILL || signum == SIGSTOP))
      continue;

    bytesig_signal_t *sig = bytesig_signal_array[signum];
    if (__predict_false(NULL == sig)) continue;

    // check repeated thread
    bool repeated = false;
    for (size_t j = 0; j < BYTESIG_PROTECTED_THREADS_MAX; j++) {
      if (__predict_false(tid == __atomic_load_n(&sig->tids[j], __ATOMIC_RELAXED))) {
        repeated = true;
        break;
      }
    }
    if (__predict_false(repeated)) continue;

    // save thread-ID and jump buffer
    size_t j = 0;
    while (1) {
      pid_t expected = 0;
      if (__atomic_compare_exchange_n(&sig->tids[j], &expected, -1, false, __ATOMIC_ACQUIRE,
                                      __ATOMIC_RELAXED)) {
        __atomic_store_n(&sig->jbufs[j], jbuf, __ATOMIC_RELAXED);
        __atomic_store_n(&sig->tids[j], tid, __ATOMIC_RELEASE);
        BYTESIG_LOG("protect_start signal %d at %zu", signum, j);
        break;  // finished
      }

      j++;
      if (__predict_false(BYTESIG_PROTECTED_THREADS_MAX == j)) j = 0;
    }
  }
}

void bytesig_unprotect(pid_t tid, const int signums[], size_t signums_cnt) {
  for (size_t i = 0; i < signums_cnt; i++) {
    int signum = signums[i];
    if (__predict_false(signum <= 0 || signum >= BYTESIG_SIG_MAX || signum == SIGKILL || signum == SIGSTOP))
      continue;

    bytesig_signal_t *sig = bytesig_signal_array[signum];
    if (__predict_false(NULL == sig)) continue;

    // free thread-ID and jump buffer
    for (size_t j = 0; j < BYTESIG_PROTECTED_THREADS_MAX; j++) {
      pid_t expected = tid;
      if (__atomic_compare_exchange_n(&sig->tids[j], &expected, 0, false, __ATOMIC_RELEASE,
                                      __ATOMIC_RELAXED)) {
        BYTESIG_LOG("protect_end signal %d at %zu", signum, j);
        break;  // finished
      }
    }
  }
}
