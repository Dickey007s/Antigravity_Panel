const zh = {
  'Antigravity account panel': 'Antigravity 账号面板',
  'Drag to another screen or along the taskbar': '拖到另一块屏幕，或沿任务栏移动',
  More: '更多', Accounts: '账号', Close: '关闭', Done: '完成',
  'Manage accounts': '管理账号', 'Manage accounts…': '管理账号…', 'Saved accounts': '已保存账号',
  '+ Capture current login': '+ 保存当前登录', 'Sign out & Re-login': '退出并重新登录',
  'Close Antigravity, clear active credential, and open fresh login': '关闭 Antigravity，清除当前登录并打开新的登录窗口',
  Settings: 'Settings', 'Settings…': 'Settings…',
  'Launch at Windows startup': '开机启动', 'Starts silently in tray': '启动后静默驻留托盘',
  'Pin panel': '固定面板', 'Stays open when unfocused · Higher graphics usage': '失焦时保持显示 · 增加图形渲染开销',
  'Auto-refresh after chat': '对话后自动刷新', 'Zero-polling watch; active account only': '无轮询，仅刷新当前账号',
  'Antigravity executable': 'Antigravity 程序路径', 'Auto-detected Antigravity.exe': '自动识别 Antigravity.exe',
  'Global panel shortcut': '全局面板快捷键', Apply: '应用', Save: '保存',
  'Desktop shortcut': '桌面快捷方式', Quit: '退出', Language: 'Language',
  'Software update': '软件更新', 'Check for updates': '检查更新', Update: '更新',
  'Checking…': '正在检查…', 'Version {version}': '版本 {version}',
  'Version {version} is available': '发现新版 {version}', 'You are up to date': '已是最新版本',
  'Release repository not configured': '未绑定发布仓库', 'Unable to check right now': '暂时无法检查',
  'Installer opened in the browser': '已在浏览器打开安装包下载',
  'Refresh quotas': '刷新额度', 'Restart on switch': '切换时重启', ON: '开', OFF: '关',
  '+ Add current Antigravity account': '+ 添加当前 Antigravity 账号',
  '5H': '5 小时', WEEK: '每周', 'Weekly quota resets {time}': '每周额度将在 {time} 重置',
  'Capturing current Antigravity login…': '正在保存当前 Antigravity 登录…',
  'Synced {account}': '已同步 {account}', account: '账号',
  'Opening {email}…': '正在启动 {email}…', 'Launched {email}': '已启动 {email}',
  'Switching to {email}…': '正在切换到 {email}…', 'Selected {email}': '已选择 {email}',
  'Switched to {email}': '已切换到 {email}', 'Marked {email} as current': '已将 {email} 设为当前账号',
  'Color for {email}': '{email} 的颜色', Yellow: '黄色', Blue: '蓝色', Green: '绿色', Red: '红色', Purple: '紫色',
  'Auto (cycle colors)': '自动（循环配色）', Auto: '自动', 'Color set to {color}': '颜色已设为{color}',
  'Automatic color restored': '已恢复自动配色', Color: '颜色', Remove: '移除', 'Removed account': '已移除账号',
  'No saved accounts. Sign in to Antigravity and capture the current login.': '没有已保存的账号。请先登录 Antigravity，再保存当前登录。',
  'Signing out & opening fresh Antigravity login…': '正在退出并打开 Antigravity 登录…',
  'Sign in inside Antigravity, then click + Capture current login': '请先登录 Antigravity，再点击「保存当前登录」',
  'Refreshing active quota…': '正在刷新当前账号额度…', 'Active quota synced': '当前账号额度已同步',
  'Enabled startup launch': '已开启开机启动', 'Disabled startup launch': '已关闭开机启动',
  'Panel pinned': '面板已固定', 'Panel unpinned': '已取消固定', 'Shortcut set to {shortcut}': '快捷键已设为 {shortcut}',
  'Settings saved': '设置已保存', 'Desktop shortcut created': '已创建桌面快捷方式',
  'Session expired. Re-login in Antigravity and sync the account.': '会话已过期。请在 Antigravity 重新登录，再同步当前账号。',
  'Remove {email} from the panel?': '从面板中移除 {email}？',
  '<1m': '不足 1 分', '{h}h': '{h}时', '{m}m': '{m}分', '{d}d': '{d}天',
  '{h}h {m}m': '{h}时 {m}分', '{d}d {h}h': '{d}天 {h}时',
};

// The two navigation labels deliberately use the other language so someone in
// the wrong locale can still find the way back. Language choices name themselves.
const enNavigation = { Settings: '设置', 'Settings…': '设置…', Language: '语言' };
let locale = 'en';
export const language = () => locale;

export function tr(key, values = {}) {
  const dictionary = locale === 'zh-CN' ? zh : enNavigation;
  const text = Object.hasOwn(dictionary, key) ? dictionary[key] : key;
  return text.replace(/\{(\w+)\}/g, (match, name) => Object.hasOwn(values, name) ? values[name] : match);
}

// Bind static text only once, before application content has been rendered.
export function bindStaticUi(root) {
  const nodes = [];
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    const key = node.nodeValue.trim();
    if (Object.hasOwn(zh, key)) nodes.push(() => { node.nodeValue = tr(key); });
  }
  for (const element of root.querySelectorAll('[aria-label], [title], [placeholder]')) {
    for (const attr of ['aria-label', 'title', 'placeholder']) {
      const key = element.getAttribute(attr);
      if (key && Object.hasOwn(zh, key)) nodes.push(() => element.setAttribute(attr, tr(key)));
    }
  }
  return (next) => {
    locale = next === 'zh-CN' ? 'zh-CN' : 'en';
    document.documentElement.lang = locale;
    for (const update of nodes) update();
  };
}
