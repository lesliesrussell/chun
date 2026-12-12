/* chun-giv: blob table, one directive per line (";" is a comment on Apple arm64) */
#ifdef __APPLE__
  .section __DATA,__const
#define SYM(x) _##x
#else
  .section .rodata
#define SYM(x) x
#endif
  .globl SYM(chun_petite)
  .globl SYM(chun_petite_end)
  .p2align 4
SYM(chun_petite):
  .incbin "build/petite.boot"
SYM(chun_petite_end):
  .byte 0
  .globl SYM(chun_scheme)
  .globl SYM(chun_scheme_end)
  .p2align 4
SYM(chun_scheme):
  .incbin "build/scheme.boot"
SYM(chun_scheme_end):
  .byte 0
  .globl SYM(chun_launcher)
  .globl SYM(chun_launcher_end)
  .p2align 4
SYM(chun_launcher):
  .incbin "build/launcher.boot"
SYM(chun_launcher_end):
  .byte 0
  .globl SYM(chun_app)
  .globl SYM(chun_app_end)
  .p2align 4
SYM(chun_app):
  .incbin "build/app.so"
SYM(chun_app_end):
  .byte 0
