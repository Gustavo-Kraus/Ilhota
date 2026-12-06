# Assinatura dos releases

A Ilhota instalada só aceita uma atualização se o executável vier com um `.sig`
(assinatura ECDSA P-256 com SHA-256, em DER) que confere com a chave pública
embutida em `src/update.rs` (`SIGN_KEY_HEX`). A mesma chave está aqui em
`assinatura-publica.pem`, que o CI usa para conferir antes de publicar.

O `.sha256` só pega arquivo corrompido (vem do mesmo release); a assinatura é o
que impede um release adulterado. A chave privada **nunca** entra no repositório.

## Assinar e conferir à mão

```sh
openssl dgst -sha256 -sign privada.pem -out ilhota.exe.sig ilhota.exe
openssl dgst -sha256 -verify packaging/assinatura-publica.pem -signature ilhota.exe.sig ilhota.exe
# "Verified OK"
```

No Windows o Git Bash já tem o `openssl`.

## Segredo do GitHub

O workflow `.github/workflows/release.yml` lê a chave privada do segredo
`ILHOTA_SIGN_KEY` (o texto PEM inteiro, com as linhas `-----BEGIN ...`). Para
criar: no GitHub, Settings › Secrets and variables › Actions › New repository
secret, nome `ILHOTA_SIGN_KEY`. Ou pela linha de comando:

```sh
gh secret set ILHOTA_SIGN_KEY < privada.pem
```

Sem o segredo o job para logo no começo, sem publicar nada. Com o segredo de
outra chave, para na conferência com `assinatura-publica.pem`.

## Trocar a chave

Quem já tem a Ilhota instalada só aceita releases assinados pela chave embutida
na versão dele. Por isso a troca leva dois releases:

1. Gere o par novo (a privada fica fora do repositório, com cópia segura):

   ```sh
   openssl ecparam -name prime256v1 -genkey -noout -out privada-nova.pem
   openssl ec -in privada-nova.pem -pubout -out nova-publica.pem
   # ponto SEC1 em hex, para o SIGN_KEY_HEX:
   openssl ec -in privada-nova.pem -pubout -outform DER | tail -c 65 | xxd -p | tr -d '\n'
   ```

2. Release de transição: copie o PEM atual para `packaging/assinatura-antiga.pem`
   e aponte o `-verify` do workflow para ele; troque `SIGN_KEY_HEX` e
   `packaging/assinatura-publica.pem` pela chave nova (o teste
   `public_pem_matches_constant` falha se os dois não forem a mesma chave) e
   publique com o segredo **ainda antigo**. Os instalados aceitam (assinado pela
   antiga) e passam a esperar a nova.
3. Depois desse release: troque o segredo `ILHOTA_SIGN_KEY` pela privada nova,
   volte o `-verify` para `assinatura-publica.pem` e apague a antiga.

Se a privada antiga vazou, não há transição segura: publique direto com a chave
nova; quem estiver numa versão antiga precisa baixar o `ilhota.exe` novo à mão.
