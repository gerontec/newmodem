/* Does the gain control of the SX1302 attenuate? Reads the live values of both radios while
 * another program receives.   usage: gain [SECONDS]
 * Attenuation 4 is the least (dec_attn_min). Below the lower thresholds, 40 for the level after
 * the decimator and 3 for the level of the radio, the control does not reduce the gain. */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>
#include <unistd.h>
int lgw_connect(int com_type, const char *path);
int lgw_reg_r(uint16_t reg, int32_t *value);
int main(int argc, char **argv)
{
    static const char *NAME[] = {"level after decimator", "level of the radio", "attenuation"};
    static int n[2][3][256];
    int seconds = argc > 1 ? atoi(argv[1]) : 60, samples = 0;
    if (lgw_connect(0, "/dev/spidev1.0")) return 1;
    for (time_t end = time(NULL) + seconds; time(NULL) < end; samples++, usleep(20000))
        for (int r = 0; r < 2; r++)
            for (int k = 0; k < 3; k++) {
                int32_t v = 0;
                lgw_reg_r((r ? 805 : 790) + k, &v);
                n[r][k][v & 255]++;
            }
    printf("%d samples in %d s\n", samples, seconds);
    for (int r = 0; r < 2; r++)
        for (int k = 0; k < 3; k++) {
            printf("radio %c, %s:", 'A' + r, NAME[k]);
            for (int v = 0; v < 256; v++) if (n[r][k][v]) printf(" %d=%d", v, n[r][k][v]);
            printf("\n");
        }
    return 0;
}
