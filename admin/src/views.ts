import type { Person, Profile, Status } from "./keycloak.ts";

const PROFILES: Record<Profile, string> = { member: "Colaborador", editor: "Editor de mapa", admin: "Administrador" };
const STATUSES: Record<Status, string> = { active: "Ativa", pending: "Convite pendente", disabled: "Desativada" };

/** Fixed texts, chosen by a code in the address: nothing from the address is ever written into the page. */
export const MESSAGES: Record<string, { text: string; error?: boolean }> = {
    invited: { text: "Pessoa cadastrada e convite enviado." },
    resent: { text: "Convite reenviado." },
    disabled: { text: "Acesso desativado. Se a pessoa estiver no mapa, sai ao recarregar a página." },
    enabled: { text: "Acesso reativado." },
    profile: { text: "Perfil alterado. Vale a partir do próximo login." },
    "email-failed": {
        text: "A pessoa foi cadastrada, mas o e-mail não saiu. Confira o envio no Keycloak e use Reenviar convite.",
        error: true,
    },
    duplicate: { text: "Já existe uma pessoa com este e-mail.", error: true },
    invalid: { text: "Confira os dados: nome, sobrenome e um e-mail válido são obrigatórios.", error: true },
    self: { text: "Você não pode desativar nem mudar o perfil do seu próprio acesso.", error: true },
    failed: { text: "Não foi possível concluir. Tente de novo; se continuar, veja o log do painel.", error: true },
};

export function escapeHtml(value: string): string {
    return value.replace(/[&<>"']/g, (char) => `&#${char.charCodeAt(0)};`);
}

export function page(title: string, body: string): string {
    return `<!doctype html>
<html lang="pt-BR">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${escapeHtml(title)}</title>
<style>
body{font:16px system-ui,sans-serif;margin:0 auto;max-width:56rem;padding:1.5rem;color:#1b2a41}
header{display:flex;justify-content:space-between;align-items:center;gap:1rem;flex-wrap:wrap}
table{width:100%;border-collapse:collapse}td,th{text-align:left;padding:.6rem .4rem;border-bottom:1px solid #ddd}
input,select,button{font:inherit;padding:.4rem .6rem;border:1px solid #bbb;border-radius:.3rem}
button{cursor:pointer;background:#1b2a41;color:#fff;border-color:#1b2a41}
form{display:inline-flex;gap:.4rem;flex-wrap:wrap;margin:.15rem 0}
.message{padding:.8rem;background:#e7f5e9;border-radius:.3rem}.error{background:#fdecea}
.scroll{overflow-x:auto}.muted{color:#667}
</style>
</head>
<body>
${body}
</body>
</html>`;
}

export function peoplePage(people: Person[], me: string, csrf: string, message: string | null): string {
    const hidden = `<input type="hidden" name="csrf" value="${csrf}">`;
    const action = (id: string, name: string, label: string): string =>
        `<form method="post" action="/users/${escapeHtml(id)}/${name}">${hidden}<button>${label}</button></form>`;
    const options = (selected: Profile): string =>
        Object.entries(PROFILES)
            .map(([key, label]) => `<option value="${key}"${key === selected ? " selected" : ""}>${label}</option>`)
            .join("");

    const rows = people
        .map((person) => {
            const self = person.id === me;
            const profile = self
                ? PROFILES[person.profile]
                : `<form method="post" action="/users/${escapeHtml(person.id)}/profile">${hidden}` +
                  `<select name="profile" aria-label="Perfil">${options(person.profile)}</select><button>Salvar</button></form>`;
            const actions = self
                ? `<span class="muted">você</span>`
                : person.status === "disabled"
                  ? action(person.id, "enable", "Reativar")
                  : `${action(person.id, "invite", person.status === "pending" ? "Reenviar convite" : "Redefinir senha")} ${action(person.id, "disable", "Desativar")}`;
            return `<tr><td>${escapeHtml(person.name)}<br><span class="muted">${escapeHtml(person.email)}</span></td><td>${STATUSES[person.status]}</td><td>${profile}</td><td>${actions}</td></tr>`;
        })
        .join("");

    const shown = message ? MESSAGES[message] : undefined;
    return page(
        "Painel de cadastro",
        `<header><h1>Colaboradores</h1><form method="post" action="/logout">${hidden}<button>Sair</button></form></header>
${shown ? `<p role="status" class="message${shown.error ? " error" : ""}">${shown.text}</p>` : ""}
<h2>Convidar</h2>
<form method="post" action="/users">${hidden}
<input name="firstName" placeholder="Nome" aria-label="Nome" required maxlength="60">
<input name="lastName" placeholder="Sobrenome" aria-label="Sobrenome" required maxlength="60">
<input name="email" type="email" placeholder="E-mail" aria-label="E-mail" required maxlength="120">
<select name="profile" aria-label="Perfil">${options("member")}</select>
<button>Enviar convite</button>
</form>
<h2>Pessoas</h2>
<div class="scroll"><table><thead><tr><th>Pessoa</th><th>Situação</th><th>Perfil</th><th>Ações</th></tr></thead><tbody>${rows}</tbody></table></div>`,
    );
}
