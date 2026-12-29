// Imagem, GIF e vídeo no alvo do motor. prop[0].x = quanto da segunda textura (dissolver);
// prop[0].y = movimento (zoom lento e partículas claras).
Texture2D a : register(t0);
Texture2D b : register(t1);
SamplerState amostra : register(s0);

float4 main(float4 pos : SV_Position) : SV_Target {
    float2 uv = pos.xy / tamanho;
    bool anda = prop[0].y > 0.5;
    if (anda) {
        float fase = fmod(tempo, 80) / 40; // 40 s para ir, 40 para voltar
        uv = (uv - 0.5) / (1 + 0.06 * (fase < 1 ? fase : 2 - fase)) + 0.5;
    }
    float3 c = lerp(a.SampleLevel(amostra, uv, 0).rgb, b.SampleLevel(amostra, uv, 0).rgb, prop[0].x);
    if (anda) {
        float celula = tamanho.y / 9;
        float2 g = pos.xy / celula + float2(sin(tempo * 0.1) * 0.4, tempo * 0.12);
        float4 r = sorte4(int2(floor(g)));
        float2 centro = 0.3 + 0.4 * r.xy + 0.15 * float2(sin(tempo * 0.5 + r.z * 6.28), cos(tempo * 0.4 + r.w * 6.28));
        float raio = tamanho.y * 0.004 * (0.5 + r.z);
        float luz = smoothstep(raio, 0, length(frac(g) - centro) * celula) * step(r.w, 0.6);
        c += luz * (0.35 + 0.25 * sin(tempo + r.x * 6.28));
    }
    return float4(c, 1);
}
