// Passo único do fim, igual para todos os tipos de papel.
// prop[0] = retângulo da mídia na tela (x, y, largura, altura); prop[1] = brilho, contraste, saturação, matiz em radianos;
// prop[2].x = espelhar.
Texture2D imagem : register(t0);
SamplerState amostra : register(s0);

float4 main(float4 pos : SV_Position) : SV_Target {
    float2 uv = (pos.xy - prop[0].xy) / prop[0].zw;
    if (any(uv < 0) || any(uv > 1)) return float4(0, 0, 0, 1);
    if (prop[2].x > 0.5) uv.x = 1 - uv.x;
    float3 c = imagem.SampleLevel(amostra, uv, 0).rgb;
    float s, co;
    sincos(prop[1].w, s, co);
    float3 eixo = 0.57735; // o dos cinzas: girar em volta dele muda só a cor
    c = c * co + cross(eixo, c) * s + eixo * dot(eixo, c) * (1 - co);
    c = lerp(dot(c, float3(0.2126, 0.7152, 0.0722)).xxx, c, prop[1].z);
    c = ((c - 0.5) * prop[1].y + 0.5) * prop[1].x;
    return float4(saturate(c), 1);
}
