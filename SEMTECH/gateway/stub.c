/* Only to link against: the gateway has the real libsx1302hal.so. */
#define S(n) int n(void) { return 0; }
S(lgw_connect) S(lgw_disconnect) S(lgw_reg_w) S(lgw_reg_r) S(lgw_mem_rb) S(sx1250_reg_w) S(sx1250_reg_r)
