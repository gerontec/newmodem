/* fetest: where does the input of an SX1302 gateway lose a signal? Receive only.
 * Records each frequency with the low noise amplifier (LNA) on and then off.
 *
 * The concentrator must have been started before (see iqcap.sh). Radio A keeps
 * its frequency because it gives the SX1302 its clock; radio B is tuned to MHZ.
 * The program then lets the SX1302 record 4096 samples (1.024 ms at 4 MS/s) at a
 * time and writes them to standard output, each block as the 4 bytes "IQ12" and
 * 4096 times Q and I as 16 bit little endian numbers.
 *
 * usage: fetest BLOCKS MHZ...      output: for each frequency BLOCKS with LNA, BLOCKS without
 */
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>

/* From libsx1302hal.so, already on the gateway */
int lgw_connect(int com_type, const char *path);
int lgw_disconnect(void);
int lgw_reg_w(uint16_t reg, int32_t value);
int lgw_reg_r(uint16_t reg, int32_t *value);
int lgw_mem_rb(uint16_t addr, uint8_t *data, uint16_t size, bool fifo);
int sx1250_reg_w(int op, uint8_t *data, uint16_t size, uint8_t chain);
int sx1250_reg_r(int op, uint8_t *data, uint16_t size, uint8_t chain);

enum { PAGE = 0, HOST_RADIO = 2, ENABLE = 1030, WRAP, FORCE, START, RAMCONFIG, SOURCE, SOURCE_B, PERIOD_0, PERIOD_1, COMPLETE };
enum { SPI = 0, RADIO_B = 1, SOURCE_RADIO_B = 3, BYTES = 16384 };

static int radio(int op, int n, const uint8_t *d)
{
    uint8_t b[8];
    for (int i = 0; i < n; i++) b[i] = d[i];
    return sx1250_reg_w(op, b, n, RADIO_B);
}

static int tune(double mhz, int gain)
{
    uint32_t f = (uint32_t)(mhz * 1e6 / 32e6 * (1 << 25) + 0.5);
    int32_t host = 0;
    /* The SX1302 controls the radios after the start: commands from here would be ignored */
    lgw_reg_w(HOST_RADIO, 1);
    lgw_reg_r(HOST_RADIO, &host);
    if (host != 1) return -1;
    int err = radio(0x80, 1, (uint8_t[]){1}); /* standby, oscillator on */
    usleep(10000);
    if (gain >= 0) err |= radio(0x0D, 3, (uint8_t[]){0x08, 0xB6, (uint8_t)gain});
    err |= radio(0x07, 2, (uint8_t[]){0, 0}); /* clear errors */
    err |= radio(0x86, 4, (uint8_t[]){f >> 24, f >> 16, f >> 8, f});
    err |= radio(0xC1, 0, NULL); /* synthesizer on */
    usleep(1000);
    err |= radio(0x82, 3, (uint8_t[]){0xFF, 0xFF, 0xFF}); /* receive */
    usleep(10000);
    uint8_t s[1] = {0}, e[3] = {0};
    err |= sx1250_reg_r(0xC0, s, 1, RADIO_B);
    err |= sx1250_reg_r(0x17, e, 3, RADIO_B);
    if ((s[0] >> 4 & 7) != 5) err |= 1;
    fprintf(stderr, "tuned %.3f MHz, status %02x (5x = receive), errors %02x%02x\n", mhz, s[0], e[1], e[2]);
    return err;
}

/* Transmit amplifiers stay off */
static int lna(int on)
{
    return lgw_reg_w(19, 1) | lgw_reg_w(28, 0) | lgw_reg_w(32, 0) | lgw_reg_w(29, on) | lgw_reg_w(33, on);
}

int main(int argc, char **argv)
{
    static uint8_t d[BYTES];
    int out = dup(1);
    dup2(2, 1);
    if (argc < 3 || lgw_connect(SPI, "/dev/spidev1.0")) return 1;
    lgw_reg_w(ENABLE, 1);
    lgw_reg_w(WRAP, 0);
    lgw_reg_w(RAMCONFIG, 0);
    lgw_reg_w(SOURCE, SOURCE_RADIO_B);
    lgw_reg_w(PERIOD_0, 7);
    lgw_reg_w(PERIOD_1, 0);
    for (int a = 2; a < argc; a++) {
        if (tune(atof(argv[a]), -1)) return 1;
        for (int on = 1; on >= 0; on--) {
            if (lna(on)) return 1;
            usleep(20000);
            for (int n = atoi(argv[1]); n; n--) {
                int32_t done = 0;
                lgw_reg_w(START, 1);
                for (int i = 0; i < 200 && done != 1; i++) { usleep(500); lgw_reg_r(COMPLETE, &done); }
                lgw_reg_w(START, 0);
                lgw_reg_w(PAGE, 1);
                lgw_mem_rb(0, d, BYTES, false);
                lgw_reg_w(PAGE, 0);
                if (write(out, "IQ12", 4) != 4) return 1;
                for (int k = 0; k < BYTES;) {
                    int w = write(out, d + k, BYTES - k);
                    if (w <= 0) return 1;
                    k += w;
                }
            }
        }
    }
    lna(1);
    lgw_reg_w(19, 0); /* amplifiers back to the SX1302 */
    lgw_disconnect();
    return 0;
}
