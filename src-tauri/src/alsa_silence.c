/* Silence ALSA's default stderr error printer (issue #113). */
#include <alsa/asoundlib.h>
#include <stdarg.h>

static void vd_alsa_error_handler(const char *file, int line,
                                 const char *function, int err,
                                 const char *fmt, ...) {
    (void)file;
    (void)line;
    (void)function;
    (void)err;
    (void)fmt;
}

void vd_install_alsa_error_handler(void) {
    snd_lib_error_set_handler(vd_alsa_error_handler);
}
