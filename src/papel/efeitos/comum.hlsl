// Colado antes de todo efeito. O efeito define `float4 main(float4 pos : SV_Position) : SV_Target`.
cbuffer Quadro : register(b0) { float tempo; float2 tamanho; float sobra_; };
cbuffer Ajustes : register(b1) { float4 prop[16]; }; // uma por propriedade, na ordem do papel.json

// triângulo único que cobre a tela, em ordem horária
float4 vs(uint i : SV_VertexID) : SV_Position { return float4(i == 2 ? 3 : -1, i == 1 ? 3 : -1, 0, 1); }

// sorteio por inteiros: não degrada com coordenadas ou tempos grandes, como o fract(sin())
uint misturar(uint x) {
    x ^= x >> 16; x *= 0x7feb352d; x ^= x >> 15; x *= 0x846ca68b; x ^= x >> 16;
    return x;
}
float sorte(int2 c) { return misturar(uint(c.x) + misturar(uint(c.y))) / 4294967295.0; }
float4 sorte4(int2 c) {
    uint h = misturar(uint(c.x) + misturar(uint(c.y)));
    return float4(h & 255, (h >> 8) & 255, (h >> 16) & 255, h >> 24) / 255.0;
}
float ruido(float2 p) {
    int2 i = int2(floor(p));
    float2 f = frac(p);
    f = f * f * (3 - 2 * f);
    return lerp(lerp(sorte(i), sorte(i + int2(1, 0)), f.x), lerp(sorte(i + int2(0, 1)), sorte(i + int2(1, 1)), f.x), f.y);
}
float fbm(float2 p) {
    float s = 0, a = 0.5;
    for (int i = 0; i < 4; i++) { s += a * ruido(p); p = p * 2.03 + 7.1; a *= 0.5; }
    return s;
}
// como o `fbm`, com metade do custo, para formas largas
float fbm2(float2 p) { return 0.55 * ruido(p) + 0.3 * ruido(p * 2.03 + 7.1); }
// quebra as faixas dos degradês escuros
float3 pontilhar(float3 c, float2 pos) { return c + (sorte(int2(pos)) - 0.5) / 255.0; }
// O `tempo` volta a zero em 21600 s: `gira(k)` dá k voltas inteiras nesse prazo, então a volta não aparece.
float gira(float k) { return tempo / 21600.0 * k; }
// passeio em círculo, para arrastar um ruído sem salto na volta
float2 roda(float k, float raio) { float s, c; sincos(6.2831853 * gira(k), s, c); return raio * float2(c, s); }
