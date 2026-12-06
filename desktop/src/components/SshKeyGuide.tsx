/** Inline 3-step beginner-friendly SSH public key setup guide. */
export function SshKeyGuide() {
  return (
    <div className="rounded-[var(--radius-control)] border border-[var(--accent)]/25 bg-[var(--accent)]/8 p-3 text-[11px] leading-relaxed text-[var(--text-secondary)]">
      <p className="font-semibold text-[var(--text-primary)]">SSH 公钥 3 步快速上手</p>
      <ol className="mt-1.5 list-decimal space-y-1 pl-4">
        <li>
          <strong className="text-[var(--text-primary)]">公钥放容器，私钥留电脑</strong>
          ：勾选下方本机或 WSL 的公钥（或点「一键生成 Ed25519
          密钥」创建），系统会自动写入容器授权列表，私钥始终只保存在你的电脑上。
          <strong className="text-[var(--text-primary)]">
            同一份个人公钥可以安全地复用到多个服务器或容器，只有需要按用途隔离权限时才需要单独生成新密钥。
          </strong>
        </li>
        <li>
          <strong className="text-[var(--text-primary)]">为什么只用公钥？</strong>
          ：容器 SSH 已禁用密码登录，仅支持公钥免密连接，更安全，且可直接用于外部终端、VS Code
          Remote-SSH 与 SFTP 文件传输。
        </li>
        <li>
          <strong className="text-[var(--text-primary)]">装好后怎么连？</strong>
          ：前往左侧「连接与日志 → 远程与连接」，可直接点击「VS Code /
          外部终端」一键连接，或点「写入 <code className="font-mono">~/.ssh/config</code>
          」后在终端输入 <code className="font-mono">ssh strata-容器名</code> 直连。
        </li>
      </ol>
    </div>
  );
}
