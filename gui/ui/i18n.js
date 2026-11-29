'use strict';
// Languages. The app is written in English; in Vietnamese, the text it shows
// is swapped for its translation as it appears. Only the app's own words are
// swapped: exact phrases from the dictionary below, and a few patterns for
// phrases with numbers or names in them. Terminals, text boxes, code, diffs,
// drawings, docs pages, transcripts and command output are never touched, so a session titled
// "Settings" stays as it is wherever titles are shown in full.

const LANGUAGES = [['en', 'English'], ['vi', 'Tiếng Việt']];

const VI = {
  // The frame: top bar, sidebar, dock.
  'Tayson': 'Tayson',
  'Accounts': 'Tài khoản', 'Account': 'Tài khoản', 'Add account': 'Thêm tài khoản', 'Library': 'Thư viện',
  'Workspace': 'Không gian làm việc', 'Sessions': 'Phiên', 'Session': 'Phiên', 'Branches': 'Nhánh', 'Prompt tree': 'Cây prompt',
  'Map': 'Bản đồ', 'Docs': 'Tài liệu', 'Rules': 'Quy tắc', 'Processes': 'Quy trình', 'Memory & notes': 'Bộ nhớ & ghi chú',
  'Memory & notes •': 'Bộ nhớ & ghi chú •', 'Memory and notes': 'Bộ nhớ và ghi chú', 'Settings': 'Cài đặt',
  'Search sessions and actions': 'Tìm phiên và thao tác', 'Search panes, sessions and actions': 'Tìm khung, phiên và thao tác',
  'New pane': 'Khung mới', 'Dock': 'Dock', 'Show dock': 'Hiện dock', 'Close dock': 'Đóng dock', 'Show or hide the dock': 'Hiện hoặc ẩn dock',
  'Search': 'Tìm', 'Hand off': 'Chuyển giao', 'All sessions': 'Tất cả phiên', 'Branches and diffs': 'Nhánh và thay đổi',
  'Repository map': 'Bản đồ kho mã', 'Architecture docs': 'Tài liệu kiến trúc', 'Rules and tests': 'Quy tắc và kiểm thử',
  'Processes: state and sequence diagrams': 'Quy trình: sơ đồ trạng thái và trình tự', 'Actions': 'Thao tác',
  'Minimize': 'Thu nhỏ', 'Maximize': 'Phóng to cửa sổ',
  'Next wallpaper': 'Hình nền tiếp theo', 'Night mode: darker panels': 'Chế độ đêm: bảng tối hơn',
  'Hand off the current pane': 'Chuyển giao khung hiện tại', 'Quit': 'Thoát', 'Quit Tayson?': 'Thoát Tayson?',

  // Accounts and usage.
  'no usage reading yet': 'chưa có số liệu sử dụng', 'usage not available': 'không có số liệu sử dụng', 'usage unknown': 'chưa rõ mức dùng',
  'Add your first account': 'Thêm tài khoản đầu tiên', 'Each account is a separate login for Claude Code, Codex or Pi.': 'Mỗi tài khoản là một lần đăng nhập riêng cho Claude Code, Codex hoặc Pi.',
  'Name': 'Tên', 'Agent': 'Tác tử', 'work, personal…': 'công việc, cá nhân…',
  'The account starts empty. Log in inside its first pane.': 'Tài khoản mới chưa có gì. Hãy đăng nhập trong khung đầu tiên của nó.',
  'tayson reads that folder where it is. Removing the account never deletes it.': 'Tayson đọc thư mục đó tại chỗ. Xoá tài khoản không bao giờ xoá thư mục.',
  'Handing off needs a second Claude Code account': 'Cần thêm một tài khoản Claude Code thứ hai để chuyển giao',

  // Workspace and panes.
  'No panes yet': 'Chưa có khung nào', 'Every pane is in the rail': 'Mọi khung đang ở dải chờ', 'Open a pane': 'Mở một khung',
  'Click a preview above to bring one back.': 'Bấm vào một bản xem trước ở trên để đưa khung trở lại.',
  'Open pane': 'Mở khung', 'Open panes': 'Khung đang mở', 'Close pane': 'Đóng khung', 'Close this pane?': 'Đóng khung này?',
  'Full size': 'Phóng to', 'Back to the grid': 'Về lưới', 'Hide to the rail': 'Ẩn vào dải chờ',
  'Its agent is in the middle of something. Closing ends it.': 'Tác tử của khung đang làm dở việc. Đóng sẽ dừng nó.',
  'It is still working: unsaved output is lost.': 'Nó vẫn đang chạy: kết quả chưa lưu sẽ mất.',
  'The program ended with an error.': 'Chương trình kết thúc với lỗi.', 'starting…': 'đang khởi động…', 'asks you': 'đang hỏi bạn',
  'ended at limit': 'dừng vì hết hạn mức', 'working': 'đang làm', 'idle': 'rảnh', 'done': 'xong', 'limit': 'hết hạn mức', 'ended': 'đã dừng',
  'Keep worktree': 'Giữ worktree', 'Remove worktree': 'Xoá worktree', 'Restore': 'Khôi phục', 'Restore your panes?': 'Khôi phục các khung?',
  'Not now': 'Để sau', 'Discard': 'Bỏ', 'Dismiss': 'Bỏ qua', 'Cancel': 'Huỷ', 'Close': 'Đóng', 'Resume': 'Tiếp tục',
  'Hand off to another account': 'Chuyển giao sang tài khoản khác', 'Hand off to…': 'Chuyển giao sang…',
  'Choose a Claude Code pane to hand off': 'Chọn một khung Claude Code để chuyển giao', 'That session is already open': 'Phiên đó đang mở',
  'Could not copy': 'Không sao chép được', 'You': 'Bạn',

  // New pane.
  'Folder': 'Thư mục', 'Start from': 'Bắt đầu từ', 'Search all sessions': 'Tìm trong mọi phiên', 'New session': 'Phiên mới',
  'start fresh in this folder': 'bắt đầu mới trong thư mục này', 'Choose a folder…': 'Chọn thư mục…', 'New worktree…': 'Worktree mới…',
  'New worktree': 'Worktree mới', 'Shell here': 'Mở shell ở đây', 'Folder path': 'Đường dẫn thư mục', 'Repository folder': 'Thư mục kho',
  'A new folder and branch are created when the pane opens.': 'Một thư mục và nhánh mới sẽ được tạo khi khung mở.',
  'unknown folder': 'thư mục không rõ', 'Not a git repository.': 'Không phải kho git.',

  // Sessions.
  'Filter sessions': 'Lọc phiên', 'Filter by title, folder or account': 'Lọc theo tiêu đề, thư mục hoặc tài khoản', 'All': 'Tất cả',
  'Reading sessions…': 'Đang đọc phiên…', 'No sessions match.': 'Không có phiên nào khớp.', 'Nothing matches.': 'Không có gì khớp.',
  'Choose a session to read it.': 'Chọn một phiên để đọc.', 'No readable messages in this session.': 'Phiên này không có tin nhắn đọc được.',
  'Preview': 'Xem trước', 'Loading…': 'Đang tải…', 'Rename session': 'Đổi tên phiên', 'Delete session': 'Xoá phiên',
  'Delete this session?': 'Xoá phiên này?', 'Session deleted': 'Đã xoá phiên', 'Edit transcript': 'Sửa bản ghi', 'Clone': 'Nhân bản',
  'Cloned into a new, separate session': 'Đã nhân bản thành một phiên mới, riêng biệt',
  'A new title for this session. Leave it empty for the automatic one.': 'Tiêu đề mới cho phiên này. Để trống để dùng tiêu đề tự động.',

  // Settings.
  'Shared with tayson': 'Dùng chung với tayson', 'This app': 'Ứng dụng này', 'Language': 'Ngôn ngữ',
  'Desktop notifications': 'Thông báo trên màn hình', 'When an agent finishes, asks you something or hits its limit': 'Khi một tác tử làm xong, hỏi bạn hoặc hết hạn mức',
  'Night mode': 'Chế độ đêm', 'Darker panels, and a darker Aurora': 'Bảng tối hơn, và Aurora tối hơn', 'Wallpaper': 'Hình nền',
  'Việt Nam': 'Việt Nam', 'The bar of buttons along the bottom': 'Thanh nút dọc cạnh dưới', 'Started in': 'Khởi động trong',
  'The bronze drums of Đông Sơn, the legend of Hồng Bàng, lotus ponds and the rice terraces of the north. These bring the Tây Sơn colours: vermilion and lacquer.':
    'Trống đồng Đông Sơn, truyền thuyết Hồng Bàng, đầm sen và ruộng bậc thang miền Bắc. Các hình nền này mang màu Tây Sơn: son đỏ và sơn mài.',
  'Copy to…': 'Sao chép sang…', 'Copy plugins, skills and MCP servers to another account': 'Sao chép plugin, skill và máy chủ MCP sang tài khoản khác',
  'Remove': 'Xoá', 'Remove account': 'Xoá tài khoản',

  // Wallpapers.
  'Aurora': 'Cực quang', 'Graphite': 'Than chì', 'Dusk ridges': 'Đồi hoàng hôn', 'Contour': 'Đường đồng mức',
  'Eclipse, rising': 'Nhật thực, đang lên', 'Eclipse, corner': 'Nhật thực, góc trên', 'Eclipse': 'Nhật thực',
  'Blue, violet and teal glows on navy': 'Ánh xanh, tím và lục lam trên nền xanh thẫm', 'Near-black, one soft light from above, a fine dot grid': 'Gần đen, một luồng sáng dịu từ trên, lưới chấm mịn',
  'An evening sky over four flat ridges': 'Trời chiều trên bốn dãy đồi', 'Deep teal with map contour lines': 'Lục lam thẫm với đường đồng mức',
  'The eclipse dips in from the top edge': 'Nhật thực ló vào từ mép trên', 'A smaller eclipse with its bead of light, top right': 'Nhật thực nhỏ với hạt sáng, góc trên bên phải',
  'The whole eclipse, high in the middle': 'Trọn nhật thực, cao ở giữa',
  'The face of a Đông Sơn bronze drum: its star, rings and lạc birds': 'Mặt trống đồng Đông Sơn: ngôi sao, các vành hoa văn và chim lạc',
  'Mountains and sea at dawn, for Âu Cơ and Lạc Long Quân': 'Núi và biển lúc bình minh, cho Âu Cơ và Lạc Long Quân',
  'A lotus pond under the moon': 'Đầm sen dưới trăng', 'Rice terraces at dusk, as in Mù Cang Chải': 'Ruộng bậc thang lúc hoàng hôn, như ở Mù Cang Chải',

  // Memory & notes.
  'Project': 'Dự án', 'Project folder': 'Thư mục dự án', 'Reload': 'Tải lại', 'Save': 'Lưu', 'No file': 'Không có tệp', 'File text': 'Nội dung tệp',
  'not created yet': 'chưa được tạo', 'unsaved changes': 'thay đổi chưa lưu', 'Save your changes?': 'Lưu thay đổi?',
  'The file open in the editor has unsaved changes.': 'Tệp đang mở trong trình sửa có thay đổi chưa lưu.',
  'every project of this account': 'mọi dự án của tài khoản này', 'this repository, all accounts': 'kho này, mọi tài khoản',
  'written by Claude for this project': 'do Claude viết cho dự án này',

  // Transcript editor.
  'Back': 'Quay lại', 'Back to sessions': 'Về danh sách phiên', 'Transcript': 'Bản ghi', 'Search blocks': 'Tìm khối',
  'Search, or kind:tool_use  name:Bash': 'Tìm, hoặc kind:tool_use  name:Bash', 'No blocks match.': 'Không có khối nào khớp.',
  'Reading the session…': 'Đang đọc phiên…', 'This session could not be opened.': 'Không mở được phiên này.',
  'This session has no blocks left.': 'Phiên này không còn khối nào.', 'No block': 'Không có khối', 'Block text': 'Nội dung khối',
  'Raw JSON': 'JSON gốc', 'Edit the block’s own JSON': 'Sửa JSON của khối', 'Apply': 'Áp dụng', 'Apply edit': 'Áp dụng sửa đổi',
  'Keep this edit?': 'Giữ sửa đổi này?', 'The block in the text box has changes that are not applied.': 'Khối trong ô văn bản có thay đổi chưa được áp dụng.',
  'Delete': 'Xoá', 'Delete block': 'Xoá khối', 'Undo': 'Hoàn tác', 'Fork': 'Rẽ nhánh', 'Cut here': 'Cắt tại đây', 'End here…': 'Kết thúc tại đây…',
  'Forked into a new session': 'Đã rẽ nhánh thành phiên mới', 'Nothing comes after this turn.': 'Không có gì sau lượt này.',
  'Save the transcript?': 'Lưu bản ghi?', 'Save over this session?': 'Ghi đè phiên này?', 'Resume it': 'Tiếp tục phiên',
  'Copy to another account': 'Sao chép sang tài khoản khác', 'Copy': 'Sao chép', 'Copy into': 'Sao chép vào', 'Into': 'Vào',
  'Plugins': 'Plugin', 'Skills': 'Skill', 'MCP servers': 'Máy chủ MCP', 'Drop it': 'Bỏ nó',
  'Add a second Claude Code account to copy to': 'Thêm một tài khoản Claude Code thứ hai để sao chép sang',
  'This session is open in a pane. You can fork it, but saving over it is refused until the pane is closed.': 'Phiên này đang mở trong một khung. Bạn có thể rẽ nhánh, nhưng không ghi đè được cho đến khi đóng khung.',
  'Skills and MCP servers with the same name in the other account are replaced. Plugins are added to the ones it has. MCP settings can hold keys, which are copied too.':
    'Skill và máy chủ MCP trùng tên ở tài khoản kia sẽ bị thay. Plugin được thêm vào những plugin đã có. Cài đặt MCP có thể chứa khoá, và chúng cũng được sao chép.',

  // Prompt tree.
  'Prompt': 'Prompt', 'This prompt': 'Prompt này', 'Copy prompt': 'Sao chép prompt', 'Prompt copied': 'Đã sao chép prompt',
  'Branch from here': 'Rẽ nhánh từ đây', 'Ask it again': 'Hỏi lại', 'Continue after': 'Tiếp tục sau', 'Resume session': 'Tiếp tục phiên',
  'Agent, last said': 'Tác tử, lời cuối', 'Changed code': 'Mã đã thay đổi', 'What the transcript records': 'Những gì bản ghi lưu lại',
  'Updates as the agent works': 'Cập nhật khi tác tử làm việc', 'Newest line': 'Dòng mới nhất', 'Prompt left behind': 'Prompt bị bỏ lại',
  'Prompt on another branch': 'Prompt ở nhánh khác', 'Resume goes to that session’s newest prompt': 'Tiếp tục sẽ đến prompt mới nhất của phiên đó',
  'Choose a prompt to see what came of it.': 'Chọn một prompt để xem kết quả của nó.', 'There is no session to show yet.': 'Chưa có phiên nào để hiển thị.',
  'This session could not be read.': 'Không đọc được phiên này.', 'No prompts are saved in this session.': 'Phiên này không lưu prompt nào.',
  'This session is in an older format whose edits and commands are not read.': 'Phiên này ở định dạng cũ; các sửa đổi và lệnh không được đọc.',
  'No file was changed by an edit tool.': 'Không có tệp nào được sửa bằng công cụ sửa.',
  'Files were edited, and no command ran after the last edit.': 'Đã sửa tệp, và không có lệnh nào chạy sau lần sửa cuối.',
  'Commands ran after the last edit, but none looks like a test.': 'Có lệnh chạy sau lần sửa cuối, nhưng không lệnh nào giống kiểm thử.',
  'The last test command run after the last edit reported an error.': 'Lệnh kiểm thử cuối cùng sau lần sửa cuối đã báo lỗi.',
  'A test command, run on its own after the last edit, succeeded. This says nothing about what the tests cover.': 'Một lệnh kiểm thử, chạy riêng sau lần sửa cuối, đã thành công. Điều này không nói gì về phạm vi của các kiểm thử.',
  'A test command ran after the last edit, but it was piped or chained, so the record does not say whether the tests passed.': 'Một lệnh kiểm thử đã chạy sau lần sửa cuối, nhưng bị nối với lệnh khác, nên bản ghi không cho biết kiểm thử có đạt hay không.',
  'Going back in the conversation leaves your files as they are now.': 'Quay lại trong hội thoại không đổi các tệp của bạn.',
  'Left behind in its session: branch to continue it': 'Bị bỏ lại trong phiên: rẽ nhánh để tiếp tục',
  'Nothing comes before the first prompt, so to ask it again, open a new pane.': 'Không có gì trước prompt đầu tiên, nên muốn hỏi lại thì hãy mở khung mới.',
  'The prompt is copied: paste it with Ctrl+V, change it and send it': 'Đã sao chép prompt: dán bằng Ctrl+V, sửa rồi gửi',
  'Branch made. The prompt could not be copied; copy it from the Prompt tree.': 'Đã rẽ nhánh. Không sao chép được prompt; hãy sao chép từ Cây prompt.',
  'Branching a Pi session has not been tried with Pi itself.': 'Rẽ nhánh phiên Pi chưa được thử với chính Pi.',
  'Ask it again: keeps only what came before, and copies the prompt for you to paste and change.': 'Hỏi lại: chỉ giữ phần trước đó, và sao chép prompt để bạn dán và sửa.',
  'you are here': 'bạn đang ở đây', 'left behind': 'bị bỏ lại', 'branch ends': 'nhánh kết thúc', 'no edits': 'không sửa', 'no result': 'không có kết quả',
  'edited, not tested': 'đã sửa, chưa kiểm thử', 'no test seen': 'không thấy kiểm thử', 'nothing ran': 'không có gì chạy', 'result unclear': 'kết quả không rõ',
  'test unclear': 'kiểm thử không rõ', 'tested': 'đã kiểm thử', 'test failed': 'kiểm thử thất bại', 'test passed': 'kiểm thử đạt',

  // Branches.
  'Changes': 'Thay đổi', 'Refresh': 'Làm mới', 'Show': 'Hiện', 'New pane here': 'Khung mới ở đây', 'No commits yet.': 'Chưa có commit nào.',
  'No file changes here.': 'Không có thay đổi tệp ở đây.', 'No text changes to show.': 'Không có thay đổi văn bản để hiển thị.',
  'Conflicts were not checked': 'Chưa kiểm tra xung đột', 'This needs Git 2.38 or newer.': 'Cần Git 2.38 trở lên.',
  'This screen only reads the repository.': 'Màn hình này chỉ đọc kho.', 'just now': 'vừa xong', 'reading…': 'đang đọc…',
  'From a trial merge of their commits. Uncommitted work is not included.': 'Từ một lần gộp thử các commit. Phần chưa commit không được tính.',

  // Map.
  'Structure': 'Cấu trúc', 'Loops': 'Vòng lặp', 'Types': 'Kiểu', 'Largest': 'Lớn nhất', 'Most referred to': 'Được tham chiếu nhiều nhất',
  'Refers to': 'Tham chiếu đến', 'Referred to by': 'Được tham chiếu bởi', 'refers to': 'tham chiếu đến', 'referred to by': 'được tham chiếu bởi',
  'it refers to': 'nó tham chiếu đến', 'refers to it': 'tham chiếu đến nó', 'reaches it through others': 'đến nó qua module khác',
  'Changed in': 'Thay đổi trong', 'Rules about it': 'Quy tắc về nó', 'Prompts that recorded edits to it': 'Các prompt đã sửa nó',
  'This repository': 'Kho này', 'Look in recent sessions too': 'Tìm cả trong các phiên gần đây', 'needs attention': 'cần xem',
  'no pane here': 'không có khung ở đây', 'nothing to review': 'không có gì cần xem lại', 'the open panes’ sessions': 'phiên của các khung đang mở',
  'the 8 newest sessions of this repository': '8 phiên mới nhất của kho này', 'Usual order of areas': 'Thứ tự khu vực thông thường',
  'Areas back in their usual order': 'Các khu vực đã về thứ tự thông thường', 'Order kept in .cockpit/map.json': 'Thứ tự được lưu trong .cockpit/map.json',
  'Drag to put this area elsewhere': 'Kéo để đặt khu vực này chỗ khác', 'No module reaches itself through others.': 'Không có module nào tự quay về chính nó qua module khác.',
  'Read from the code without running it. Click a module to see its references.': 'Đọc từ mã mà không chạy. Bấm vào một module để xem các tham chiếu.',
  'A loop: each module in it reaches every other through references.': 'Một vòng lặp: mỗi module trong đó đến được mọi module khác qua tham chiếu.',
  'A loop is not a bug by itself. It does mean none of its modules can become a separate library without the others, unless a reference is removed.':
    'Vòng lặp tự nó không phải lỗi. Nhưng nó có nghĩa là không module nào trong đó tách thành thư viện riêng được nếu không có các module kia, trừ khi bỏ một tham chiếu.',
  'This folder could not be mapped. Choose a folder inside a git repository.': 'Không lập bản đồ được thư mục này. Hãy chọn một thư mục trong kho git.',
  'Areas come from .cockpit/map.json in the repository.': 'Các khu vực lấy từ .cockpit/map.json trong kho.',
  'Drag an area by its name to put it elsewhere; the order is kept in .cockpit/map.json.': 'Kéo một khu vực theo tên để đặt chỗ khác; thứ tự được lưu trong .cockpit/map.json.',
  'Only edits made with an edit tool are recorded, not ones by shell commands or sub-agents.': 'Chỉ các sửa đổi bằng công cụ sửa được ghi lại, không gồm lệnh shell hay tác tử con.',

  // Docs.
  'Diagrams': 'Sơ đồ', 'Page': 'Trang', 'Write': 'Ghi', 'Update all': 'Cập nhật tất cả', 'Update this page': 'Cập nhật trang này',
  'Check again': 'Kiểm tra lại', 'Reading the code…': 'Đang đọc mã…', 'Areas and the references between them': 'Các khu vực và tham chiếu giữa chúng',
  'all up to date': 'đã cập nhật hết', 'up to date': 'đã cập nhật', 'out of date': 'đã cũ', 'not written': 'chưa ghi', 'markers damaged': 'dấu mốc bị hỏng',
  'no longer applies': 'không còn áp dụng', 'some pages need you': 'vài trang cần bạn xem',
  'This folder has no pages to show. Choose a folder inside a git repository.': 'Thư mục này không có trang nào. Hãy chọn một thư mục trong kho git.',
  'This page has no diagram. See its text under Markdown.': 'Trang này không có sơ đồ. Xem nội dung ở phần Markdown.',

  // Processes.
  'Process': 'Quy trình', 'New process': 'Quy trình mới', 'Diagram': 'Sơ đồ', 'Code': 'Mã', 'Page text': 'Nội dung trang', 'Edit': 'Sửa',
  'Edit page': 'Sửa trang', 'Save page': 'Lưu trang', 'Start page': 'Tạo trang', 'Draft with an agent': 'Nhờ tác tử viết nháp',
  'Copy request': 'Sao chép yêu cầu', 'Copied. Paste it to an agent.': 'Đã sao chép. Hãy dán cho một tác tử.', 'Mark reviewed': 'Đánh dấu đã xem xét',
  'I checked it': 'Tôi đã kiểm tra', 'Mark this process reviewed?': 'Đánh dấu quy trình này đã xem xét?', 'Keep editing': 'Sửa tiếp',
  'Discard your changes?': 'Bỏ các thay đổi?', 'The page on disk stays as it is.': 'Trang trên đĩa giữ nguyên.', 'Check model': 'Kiểm tra mô hình',
  'Install Quint?': 'Cài Quint?', 'Install and check': 'Cài và kiểm tra', 'Installing Quint…': 'Đang cài Quint…', 'Another check is running': 'Đang có lần kiểm tra khác',
  'States': 'Trạng thái', 'Sequence': 'Trình tự', 'States: what it can be in, and what moves it': 'Trạng thái: nó có thể ở đâu, và điều gì đẩy nó đi',
  'Sequence: who asks whom, in what order': 'Trình tự: ai hỏi ai, theo thứ tự nào', 'Kind': 'Loại', 'Label': 'Nhãn', 'From': 'Từ', 'To': 'Đến',
  'New': 'Mới', 'Add': 'Thêm', 'Rename': 'Đổi tên', 'New state': 'Trạng thái mới', 'New step': 'Bước mới', 'New message': 'Tin nhắn mới',
  'New participant': 'Bên tham gia mới', 'Edit step': 'Sửa bước', 'Edit message': 'Sửa tin nhắn', '+ State': '+ Trạng thái', '+ Step': '+ Bước',
  '+ Message': '+ Tin nhắn', '+ Participant': '+ Bên tham gia', 'Dashed': 'Nét đứt', 'Reset layout': 'Đặt lại bố cục', 'Open in the map': 'Mở trong bản đồ',
  'Code it is about': 'Mã liên quan', 'Add a step from it': 'Thêm bước từ đây', 'Everything else at this point': 'Mọi trường hợp khác tại điểm này',
  'Added to the page.': 'Đã thêm vào trang.', 'Changed in the page.': 'Đã đổi trong trang.', 'Deleted from the page.': 'Đã xoá khỏi trang.',
  'Renamed in the page.': 'Đã đổi tên trong trang.', 'Give it a name.': 'Hãy đặt tên.', 'A message needs words.': 'Tin nhắn cần có nội dung.',
  'Choose where it goes from and to.': 'Chọn điểm đi và điểm đến.', 'Place the states automatically again': 'Tự xếp lại các trạng thái',
  'Moved. The order is in the page, so GitHub shows it too.': 'Đã di chuyển. Thứ tự nằm trong trang, nên GitHub cũng hiển thị.',
  'Drag a state to move it; click one to rename or delete it.': 'Kéo một trạng thái để di chuyển; bấm vào để đổi tên hoặc xoá.',
  'Drag a participant to reorder; click one to rename or delete it.': 'Kéo một bên tham gia để sắp xếp lại; bấm vào để đổi tên hoặc xoá.',
  'Reading the processes…': 'Đang đọc các quy trình…', 'draft, not reviewed': 'bản nháp, chưa xem xét', 'not reviewed': 'chưa xem xét',
  'as reviewed': 'như đã xem xét', 'changed since review': 'đã đổi từ lần xem xét', 'code changed': 'mã đã đổi', 'diagram edited': 'sơ đồ đã sửa',
  'no code': 'không có mã', 'not checked': 'chưa kiểm tra', 'not found': 'không tìm thấy', 'model fails': 'mô hình không đạt',
  'model file missing': 'thiếu tệp mô hình', 'model changed since': 'mô hình đã đổi', 'held, model changed since': 'đã đạt, mô hình đã đổi sau đó',
  'could not check': 'không kiểm tra được', 'check cancelled': 'đã huỷ kiểm tra', 'timed out': 'quá thời gian', 'the check ran out of time': 'lần kiểm tra hết thời gian',
  'breaks the invariant': 'phá vỡ bất biến', 'nothing changed': 'không có gì đổi', 'process page': 'trang quy trình', '(no label)': '(không nhãn)',
  'what is asked or said': 'điều được hỏi hoặc nói', 'what makes it move': 'điều làm nó chuyển', 'such as copying': 'ví dụ: đang sao chép',
  'such as Desktop app': 'ví dụ: Ứng dụng máy tính', 'What Quint printed': 'Quint đã in ra',
  'Quint could not check the model': 'Quint không kiểm tra được mô hình', 'Quint could not check the model. Its output is below.': 'Quint không kiểm tra được mô hình. Kết quả ở bên dưới.',
  'The check was cancelled.': 'Lần kiểm tra đã bị huỷ.', 'The check ran out of time. The model may have too many states; make it smaller.': 'Lần kiểm tra hết thời gian. Mô hình có thể có quá nhiều trạng thái; hãy làm nó nhỏ hơn.',
  'The steps could not be read from the output.': 'Không đọc được các bước từ kết quả.', 'Checking needs more': 'Cần thêm để kiểm tra',
  'Java 17 or newer': 'Java 17 trở lên', 'This cannot be checked until the page is fixed.': 'Không thể kiểm tra cho đến khi trang được sửa.',
  'To link one, add a line like this to the page:': 'Để liên kết, thêm một dòng như sau vào trang:',
  'See docs/models/README.md in this repository for one that is checked.': 'Xem docs/models/README.md trong kho này để có ví dụ đã được kiểm tra.',
  'There is no state or sequence diagram to draw. See the Page tab.': 'Không có sơ đồ trạng thái hay trình tự để vẽ. Xem thẻ Trang.',
  'Checking every reachable state… This can take a few minutes; it stops after 10.': 'Đang kiểm tra mọi trạng thái có thể đạt tới… Có thể mất vài phút; dừng sau 10 phút.',
  'No one has checked this against the code yet. Read the linked code for each step, then mark it reviewed.': 'Chưa ai đối chiếu điều này với mã. Đọc mã liên kết của từng bước, rồi đánh dấu đã xem xét.',
  'No code is linked, so nothing will flag this page when behaviour changes.': 'Không có mã nào được liên kết, nên sẽ không có gì báo khi hành vi thay đổi.',
  'This step names no code, so nothing will flag it when behaviour changes. Edit the step to link some.': 'Bước này không gắn mã nào, nên sẽ không có gì báo khi hành vi thay đổi. Hãy sửa bước để liên kết mã.',
  'The diagram was edited since the review. Check the new version against the code.': 'Sơ đồ đã được sửa sau lần xem xét. Hãy đối chiếu bản mới với mã.',
  'Linked code changed since the review. The diagram may or may not still be true: read what changed.': 'Mã liên kết đã đổi sau lần xem xét. Sơ đồ có thể còn đúng hoặc không: hãy đọc phần đã đổi.',
  'A person checked this, and neither the diagrams nor the linked code has changed since. Code that no step links to is not watched.': 'Một người đã kiểm tra, và cả sơ đồ lẫn mã liên kết đều chưa đổi từ đó. Mã không được bước nào liên kết thì không được theo dõi.',
  'Marked reviewed. The record is in the page, so it shows in git.': 'Đã đánh dấu xem xét. Bản ghi nằm trong trang, nên hiện trong git.',
  'A process page holds a state or sequence diagram, with each step linked to the code that does it.': 'Một trang quy trình chứa sơ đồ trạng thái hoặc trình tự, mỗi bước liên kết với mã thực hiện nó.',
  'No processes yet. Start one for something that goes through steps and can fail, such as a handoff or signing in.': 'Chưa có quy trình nào. Hãy tạo một cái cho việc đi qua nhiều bước và có thể thất bại, như chuyển giao hay đăng nhập.',
  '“Reviewed” means a person said so. It is not a proof, and behaviour in code that no step links to can change unnoticed.': '“Đã xem xét” nghĩa là một người đã xác nhận. Đó không phải bằng chứng, và hành vi trong mã không được bước nào liên kết có thể đổi mà không ai biết.',
  'Markdown with ```mermaid blocks of type stateDiagram-v2 or sequenceDiagram. A “%% code: path#item” line links the step below it.': 'Markdown với các khối ```mermaid loại stateDiagram-v2 hoặc sequenceDiagram. Một dòng “%% code: path#item” liên kết bước ngay dưới nó.',

  // Rules.
  'Rule': 'Quy tắc', 'New rule': 'Quy tắc mới', 'Edit rule': 'Sửa quy tắc', 'Save rule': 'Lưu quy tắc', 'Delete rule': 'Xoá quy tắc',
  'Delete this rule?': 'Xoá quy tắc này?', 'What must hold': 'Điều phải luôn đúng', 'Test': 'Kiểm thử', 'Test command': 'Lệnh kiểm thử',
  'File': 'Tệp', 'Function or type': 'Hàm hoặc kiểu', 'Add link': 'Thêm liên kết', 'Run test': 'Chạy kiểm thử', 'Cancel test': 'Huỷ kiểm thử',
  'Running…': 'Đang chạy…', 'Run this command?': 'Chạy lệnh này?', 'Approve and run': 'Cho phép và chạy', 'Another test is running': 'Đang có kiểm thử khác chạy',
  'Checking the rules…': 'Đang kiểm tra các quy tắc…', 'Add a rule to see how it stands.': 'Thêm một quy tắc để xem tình trạng.',
  '(no output)': '(không có kết quả)', 'no test': 'không có kiểm thử', 'no tests ran': 'không có kiểm thử nào chạy', 'not run here': 'chưa chạy ở đây',
  'link broken': 'liên kết hỏng', 'cannot be read': 'không đọc được', 'changed elsewhere': 'đã đổi ở nơi khác', 'command changed': 'lệnh đã đổi',
  'code changed during run': 'mã đổi trong lúc chạy', 'passed on older code': 'đạt trên mã cũ hơn', 'passed on this code': 'đạt trên mã này',
  'passed, other code changed': 'đạt, mã khác đã đổi', 'succeeded, but no test seems to have run': 'thành công, nhưng hình như không có kiểm thử nào chạy',
  'test cancelled': 'đã huỷ kiểm thử', 'test timed out': 'kiểm thử quá thời gian', 'Changed in another checkout': 'Đã đổi ở bản checkout khác',
  'No open pane works there.': 'Không có khung nào đang làm việc ở đó.', 'Marked reviewed against the code as it is now': 'Đã đánh dấu xem xét với mã hiện tại',
  'A failed handoff leaves nothing behind in the other account': 'Chuyển giao thất bại không để lại gì ở tài khoản kia',
  'file, such as rust/src/handoff.rs': 'tệp, ví dụ rust/src/handoff.rs', 'item, or empty for the whole file': 'mục, hoặc để trống cho cả tệp',
  'optional, such as cargo test --lib handoff': 'tuỳ chọn, ví dụ cargo test --lib handoff',
  'No test command. Edit the rule to add one.': 'Chưa có lệnh kiểm thử. Hãy sửa quy tắc để thêm.',
  'None. Without a link, nothing flags this rule when code changes.': 'Không có. Không có liên kết thì sẽ không có gì báo khi mã thay đổi.',
  'A link no longer leads to code. Edit the rule’s links.': 'Một liên kết không còn dẫn đến mã. Hãy sửa các liên kết của quy tắc.',
  'It ran on exactly the code in this checkout now.': 'Nó đã chạy trên đúng mã trong bản checkout này.',
  'The code changed while it ran, so it cannot be tied to either version.': 'Mã đã đổi trong lúc chạy, nên không gắn được với phiên bản nào.',
  'The linked code changed since, so this result is about older code.': 'Mã liên kết đã đổi sau đó, nên kết quả này là của mã cũ.',
  'The rule’s command has changed since: this ran the old one.': 'Lệnh của quy tắc đã đổi: lần này chạy lệnh cũ.',
  'This command has not been approved on this computer. You will be asked before it runs.': 'Lệnh này chưa được cho phép trên máy này. Bạn sẽ được hỏi trước khi nó chạy.',
  'Other code changed since. The linked code is the same, but a test can depend on more than what is linked.': 'Mã khác đã đổi. Mã liên kết vẫn vậy, nhưng kiểm thử có thể phụ thuộc vào nhiều hơn phần được liên kết.',
  'Read the changed code. Then either fix it, change the rule, or mark the rule reviewed to say it still describes this code. Reviewing does not test anything.':
    'Đọc phần mã đã đổi. Rồi sửa nó, đổi quy tắc, hoặc đánh dấu đã xem xét để xác nhận quy tắc vẫn đúng với mã này. Xem xét không kiểm thử gì cả.',
  'A flag means linked code changed, not that the rule is broken. A passing test is evidence about what it checks, not proof of the rule.':
    'Cờ báo nghĩa là mã liên kết đã đổi, không phải quy tắc bị phá. Kiểm thử đạt là bằng chứng về điều nó kiểm tra, không phải chứng minh quy tắc.',
  'No rules yet. A rule says what must always hold, such as “a failed handoff leaves nothing behind”, and names the code it is about.':
    'Chưa có quy tắc nào. Một quy tắc nói điều phải luôn đúng, như “chuyển giao thất bại không để lại gì”, và chỉ ra mã liên quan.',

  // Found in the app after the first pass.
  'starting': 'đang khởi động', 'Uncommitted changes': 'Thay đổi chưa commit', 'broken': 'hỏng', 'reviewed': 'đã xem xét', 'Model': 'Mô hình',
  'modules': 'module', 'references': 'tham chiếu', 'lines': 'dòng', '· after the last edit': '· sau lần sửa cuối',
  '· result may not be the test’s': '· kết quả có thể không phải của kiểm thử', 'Dashed, as a reply is drawn': 'Nét đứt, như cách vẽ một lời đáp',
  'Areas are folders. To group modules your way, add .cockpit/map.json: {"areas":[{"name":"…","paths":["src/x/"]}]}':
    'Các khu vực là thư mục. Để nhóm module theo ý bạn, thêm .cockpit/map.json: {"areas":[{"name":"…","paths":["src/x/"]}]}',
  'Rust, Python, Java, Go, C, C++ and Zig are parsed; their tests are left out. JavaScript and TypeScript are matched by text, which is rougher. Other languages are not shown. Calls through traits, interfaces or values, and what is decided while the code runs, are not seen.':
    'Rust, Python, Java, Go, C, C++ và Zig được phân tích cú pháp; phần kiểm thử được bỏ qua. JavaScript và TypeScript được so khớp theo văn bản, nên thô hơn. Các ngôn ngữ khác không được hiển thị. Lời gọi qua trait, interface hay giá trị, và những gì quyết định lúc chạy, đều không thấy được.',
  'Saving writes the page. In Rust, Python, Java, Go, C, C++ and Zig a link can name one item, as file#function or file#Type::method.':
    'Lưu sẽ ghi trang. Với Rust, Python, Java, Go, C, C++ và Zig, một liên kết có thể chỉ tới một mục, như file#function hoặc file#Type::method.',
  'Saving writes .cockpit/rules.json. A new link is taken as reviewed against the code as it is now. In Rust, Python, Java, Go, C, C++ and Zig, an item can be a function, a type or class, or Type::method.':
    'Lưu sẽ ghi .cockpit/rules.json. Liên kết mới được coi như đã xem xét với mã hiện tại. Với Rust, Python, Java, Go, C, C++ và Zig, một mục có thể là hàm, kiểu hoặc lớp, hay Type::method.',
  'Pages live in docs/architecture. Diagrams are made from the code, without AI. Text outside cockpit’s markers is yours. “Up to date” says the diagrams match the code, not that the text still does.':
    'Các trang nằm trong docs/architecture. Sơ đồ được tạo từ mã, không dùng AI. Văn bản ngoài dấu mốc của cockpit là của bạn. “Đã cập nhật” nghĩa là sơ đồ khớp với mã, không phải phần văn bản vẫn còn đúng.',
  'No model is linked to this process. A model describes its steps in Quint. Checking it tries every order of the steps, and every step failing, for a state that breaks a rule: two hand-offs at once, say. It runs on this computer and uses no AI.':
    'Quy trình này chưa liên kết mô hình nào. Mô hình mô tả các bước bằng Quint. Kiểm tra sẽ thử mọi thứ tự của các bước, và mọi bước thất bại, để tìm trạng thái phá vỡ một quy tắc: ví dụ hai lần chuyển giao cùng lúc. Nó chạy trên máy này và không dùng AI.',
  'This writes a page with an example to replace, in docs/architecture/flows. Write it yourself, or have an agent draft it. It shows as broken until the example links point at real code.':
    'Thao tác này tạo một trang có ví dụ để thay, trong docs/architecture/flows. Bạn tự viết, hoặc nhờ một tác tử viết nháp. Trang sẽ hiện là hỏng cho đến khi các liên kết ví dụ trỏ tới mã thật.',
};

// Phrases with numbers or names in them: [pattern, replacement, and where
// the app uses it when the pattern could also match someone's own text].
const VI_PATTERNS = [
  [/^(\d+) panes?$/, '$1 khung'],
  [/^(\d+) files?$/, '$1 tệp'],
  [/^(\d+) states$/, '$1 trạng thái'],
  [/^(\d+) lines$/, '$1 dòng'],
  [/^(\d+)k lines$/, '$1k dòng'],
  [/^(\d+) ?([smhd]) ago$/, (_, n, u) => `${n} ${{ s: 'giây', m: 'phút', h: 'giờ', d: 'ngày' }[u]} trước`],
  [/^(\d+) min ago$/, '$1 phút trước'], [/^(\d+) h ago$/, '$1 giờ trước'], [/^(\d+) d ago$/, '$1 ngày trước'],
  [/^Open a pane to start an agent in (.+)\.$/s, 'Mở một khung để chạy tác tử trong $1.'],
  [/^(\d+) panes? will stop\. The layout is saved, so you can restore (?:it|them) next time\.$/, '$1 khung sẽ dừng. Bố cục được lưu, lần sau bạn có thể khôi phục.'],
  [/^([\s\S]*)\n\nAgents restart and continue their sessions\.$/, (_, head) => `${viBits(head)}\n\nCác tác tử sẽ khởi động lại và tiếp tục phiên của mình.`],
  [/^Added (.+)$/, 'Đã thêm $1', '.toast'], [/^Removed (.+)$/, 'Đã xoá $1', '.toast'], [/^Remove (.+)\?$/, 'Xoá $1?', '.navy'],
  [/^Could not start: (.+)$/s, 'Không khởi động được: $1'], [/^Not restored: (.+)$/s, 'Không khôi phục: $1', '.toast'],
  [/^Hand off to (.+)$/, 'Chuyển giao sang $1'], [/^Handed off to (.+)$/, 'Đã chuyển giao sang $1', '.toast'], [/^Handoff failed: (.+)$/s, 'Chuyển giao thất bại: $1'],
  [/^Close the pane in worktree (.+)$/, 'Đóng khung trong worktree $1'], [/^Wallpaper: (.+)$/, 'Hình nền: $1'],
  [/^Use the login and sessions already in (.+)$/, 'Dùng đăng nhập và phiên có sẵn trong $1'], [/^uses (.+)$/, 'dùng $1', '#settings'],
  [/^current · (.+)$/, 'hiện tại · $1'], [/^(.+) · new worktree$/, '$1 · worktree mới'], [/^(.+) · new session in the folder you type$/, '$1 · phiên mới trong thư mục bạn nhập'],
  [/^(.+) hit its usage limit$/, '$1 đã hết hạn mức sử dụng'], [/^(.+) is not installed$/, '$1 chưa được cài'],
  [/^(.+) is not installed on this computer, so its panes cannot start yet\.$/, '$1 chưa được cài trên máy này, nên chưa mở khung được.'],
  [/^(.+) is at its usage limit, so this session ended\. Continue it in another account\?$/, '$1 đã hết hạn mức, nên phiên này dừng. Tiếp tục ở tài khoản khác?'],
  [/^“(.+)” is copied to the account you choose and resumed there\.$/, '“$1” được sao chép sang tài khoản bạn chọn và tiếp tục ở đó.'],
  [/^The session in “(.+)” is copied and resumed in the same place\. The old pane closes only after the new one starts\.$/, 'Phiên trong “$1” được sao chép và tiếp tục ở cùng chỗ. Khung cũ chỉ đóng khi khung mới đã chạy.'],
  [/^The worktree is clean, with (\d+) commit\(s\) of its own\. Removing it deletes the folder and keeps the branch\.$/, 'Worktree sạch, có $1 commit riêng. Xoá nó sẽ xoá thư mục và giữ lại nhánh.'],
  [/^(\d+) file\(s\) changed and not committed, so the worktree is kept\.$/, '$1 tệp đã đổi mà chưa commit, nên worktree được giữ lại.'],
  [/^(\d+) shown · newest (\d+) across accounts$/, 'hiển thị $1 · $2 mới nhất trên mọi tài khoản'],
  [/^(.+) · (\d+) sessions(.*)$/, '$1 · $2 phiên$3'],
  // An account's usage line, such as "5h 97% · 7d 40% · at limit, resets in 2h".
  [/^((?:5h|7d) \d+%(?: · (?:5h|7d) \d+%)?)((?: · .+)?)$/, (_, head, tail) => head + tail
    .replace(/at limit, resets in (\d+)([smhd])/, (__, n, u) => `hết hạn mức, đặt lại sau ${n} ${{ s: 'giây', m: 'phút', h: 'giờ', d: 'ngày' }[u]}`)
    .replace('at limit', 'hết hạn mức').replace(/reading (\d+)([hd]) old/, (__, n, u) => `số liệu cũ ${n} ${u === 'h' ? 'giờ' : 'ngày'}`)],
  [/^(\d+)% used$/, 'đã dùng $1%'], [/^(.+) · (\d+)% used$/, '$1 · đã dùng $2%'],
  [/^tayson forgets this account\. Its folder, (.+), is not tayson's and is kept\.$/, 'Tayson quên tài khoản này. Thư mục của nó, $1, không thuộc Tayson nên được giữ lại.'],
  [/^Its login, sessions and settings in (.+) are deleted\. This cannot be undone\.\n\nType the account's name to confirm\.$/s, 'Đăng nhập, phiên và cài đặt trong $1 sẽ bị xoá. Không thể hoàn tác.\n\nGõ tên tài khoản để xác nhận.'],
  [/^“(.+)” and its saved data are removed from (.+)\. This cannot be undone\.$/, '“$1” và dữ liệu đã lưu của nó sẽ bị xoá khỏi $2. Không thể hoàn tác.'],
  [/^\((\d+) thinking blocks? left out\)$/, '($1 khối suy nghĩ được bỏ qua)'],
  [/^Copy from (.+)$/, 'Sao chép từ $1'], [/^Copied into (.+)\. Panes you open for it from now on will have it\.$/, 'Đã sao chép vào $1. Các khung bạn mở cho nó từ giờ sẽ có.'],
  [/^Delete (\d+) ticked$/, 'Xoá $1 mục đã chọn'], [/^Delete (.+)\?$/, 'Xoá $1?', '.navy'], [/^Turn (\d+) · (.+)$/, 'Lượt $1 · $2'],
  [/^End after turn (\d+)$/, 'Kết thúc sau lượt $1'], [/^Fork: (.+)$/, 'Rẽ nhánh: $1'], [/^Branch: (.+)$/, 'Nhánh: $1'],
  [/^Saved\. The old file is kept as (.+)$/, 'Đã lưu. Tệp cũ được giữ là $1'], [/^Select block (.+)$/, 'Chọn khối $1'],
  [/^“(.+)” has changes in the editor that are not saved\.$/, '“$1” có thay đổi trong trình sửa chưa được lưu.'],
  [/^(\d+) tool calls?\. Changes made by shell commands or by sub-agents are not counted as edits\.$/, '$1 lần gọi công cụ. Thay đổi bằng lệnh shell hay tác tử con không được tính là sửa.'],
  [/^(\d+) tools?$/, '$1 công cụ'],
  [/^Show (.+)$/, 'Hiện $1', 'button'], [/^(.+) \((.+)\) is working here$/, '$1 ($2) đang làm việc ở đây'],
  [/^(.+) and (.+) would conflict in (.+)$/, '$1 và $2 sẽ xung đột ở $3'],
  [/^(\d+) files? (?:is |are )?being changed in more than one checkout$/, '$1 tệp đang được đổi ở nhiều bản checkout'],
  [/^(\d+) pages? to update$/, '$1 trang cần cập nhật'], [/^(\d+) modules$/, '$1 module'], [/^(.+): not found$/, '$1: không tìm thấy'],
  [/^(\d+) files? · (.+)$/, '$1 tệp · $2'], [/^… (\d+) more lines not shown$/, '… thêm $1 dòng không hiển thị'],
  [/^(.+) · (\d+) checkouts? · compared with (.+)$/, '$1 · $2 bản checkout · so với $3'],
  [/^No recent commit on (.+) changes (.+)$/, 'Không có commit gần đây trên $1 đổi $2'],
  [/^(\d+) to update$/, '$1 cần cập nhật'], [/^Write (.+)\?$/, 'Ghi $1?', '.navy'], [/^Wrote (.+)\. Look them over before committing\.$/, 'Đã ghi $1. Hãy xem lại trước khi commit.'],
  [/^\+ (\d+) more$/, '+ $1 nữa'], [/^(\d+ )?loops?$/, '$1vòng lặp'],
  [/^(\d+) modules reach each other through references\.$/, '$1 module đến được nhau qua tham chiếu.'],
  [/^(.+) changed in more than one checkout\.$/, '$1 đã đổi ở nhiều bản checkout.'],
  [/^(\d+) of (\d+) other modules reach this one through references\. That is where to look after changing it, not proof that they are affected\.$/, '$1 trên $2 module khác đến được module này qua tham chiếu. Đó là chỗ nên xem sau khi sửa nó, không phải bằng chứng chúng bị ảnh hưởng.'],
  [/^No recorded edit to this file in (.+)\.$/, 'Không có sửa đổi nào được ghi cho tệp này trong $1.'],
  [/^Compared with (.+)\. Click a checkout to show only its changes\.$/, 'So với $1. Bấm vào một bản checkout để chỉ hiện thay đổi của nó.'],
  [/^(\d+) of (\d+) need you$/, '$1 trên $2 cần bạn xem'], [/^Linked code \((\d+)\)$/, 'Mã liên kết ($1)'], [/^Model \((.+)\)$/, 'Mô hình ($1)'],
  [/^(.+) holds in every reachable state$/, '$1 đúng ở mọi trạng thái có thể đạt tới'], [/^found a run that breaks (.+)$/, 'tìm thấy một lần chạy phá vỡ $1'],
  [/^breaks (.+)$/, 'phá vỡ $1', '#flows'], [/^module (.+) · invariant (.+)$/, 'module $1 · bất biến $2'],
  [/^Prompts that edited (.+)$/, 'Các prompt đã sửa $1'], [/^Ran: (.+)$/, 'Đã chạy: $1'],
  [/^(.+), nothing to review$/, '$1, không có gì cần xem lại'],
  [/^“(.+)” is removed from \.cockpit\/rules\.json\. Git can bring it back if it was committed\.$/, '“$1” bị xoá khỏi .cockpit/rules.json. Git có thể khôi phục nếu đã commit.'],
];

// Sentences inside text built from parts, such as a dialog that joins two
// explanations: each is swapped where it appears.
const VI_SENTENCES = [
  [/(\d+) panes? will stop\./g, '$1 khung sẽ dừng.'],
  [/The layout is saved, so you can restore (?:it|them) next time\./g, 'Bố cục được lưu, lần sau bạn có thể khôi phục.'],
  [/Agents restart and continue their sessions\./g, 'Các tác tử sẽ khởi động lại và tiếp tục phiên của mình.'],
  [/(\d+) more blocks? (?:goes|go) with (?:it|them), so no tool call is left without its result\./g, '$1 khối nữa đi kèm, để không lời gọi công cụ nào thiếu kết quả.'],
  [/(\d+) sub-agent transcripts? will be set aside when you save\./g, '$1 bản ghi tác tử con sẽ được để riêng khi bạn lưu.'],
  [/Nothing is written until you save, and Undo brings it back\./g, 'Chưa có gì được ghi cho đến khi bạn lưu, và Hoàn tác sẽ đưa nó trở lại.'],
  [/Keeps turns 1–(\d+) and drops (\d+) turns? with (\d+) tool calls?\./g, 'Giữ lượt 1–$1 và bỏ $2 lượt cùng $3 lời gọi công cụ.'],
  [/Turn (\d+) is kept too: it holds the result of a tool called by turn (\d+)\./g, 'Lượt $1 cũng được giữ: nó chứa kết quả của công cụ do lượt $2 gọi.'],
  [/Nothing comes after this turn\./g, 'Không có gì sau lượt này.'],
  [/Fork makes a new session that ends here and leaves this one alone\./g, 'Rẽ nhánh tạo một phiên mới kết thúc tại đây và để nguyên phiên này.'],
  [/Cut here changes this session, once you save\./g, 'Cắt tại đây sẽ đổi phiên này, khi bạn lưu.'],
  [/Files on disk are not touched either way\./g, 'Dù chọn cách nào, các tệp trên đĩa cũng không bị động đến.'],
  [/Turns (\d+) → (\d+)\. Blocks (\d+) → (\d+)\./g, 'Lượt $1 → $2. Khối $3 → $4.'],
  [/A backup of the file as it is now is kept beside it\./g, 'Một bản sao lưu của tệp hiện tại được giữ bên cạnh.'],
  [/Close this session anywhere else it is running first\./g, 'Hãy đóng phiên này ở mọi nơi khác đang chạy trước.'],
  [/Not drawn here \(GitHub may draw them\):/g, 'Không vẽ ở đây (GitHub có thể vẽ):'],
  [/(\d+) (?:steps?|messages?) to or from it go too\./g, '$1 bước hoặc tin nhắn đi hay đến nó cũng bị xoá.'],
  [/The page is changed; git can bring it back\./g, 'Trang sẽ thay đổi; git có thể khôi phục.'],
  [/Its id in the page is (.+?); renaming changes only what is shown\./g, 'Mã của nó trong trang là $1; đổi tên chỉ đổi phần hiển thị.'],
  [/These lines name a model but could not be read:/g, 'Các dòng này nêu một mô hình nhưng không đọc được:'],
  [/No reachable state breaks (\S+?): (\d+) checked\./g, 'Không trạng thái nào đạt tới được phá vỡ $1: đã kiểm tra $2.'],
  [/No reachable state breaks (\S+?)\./g, 'Không trạng thái nào đạt tới được phá vỡ $1.'],
  [/That is about the model; code it leaves out, or that does something else, is not covered\./g, 'Điều này nói về mô hình; mã nằm ngoài mô hình, hoặc làm khác đi, không được bao gồm.'],
  [/A run of (\d+) steps? reaches a state where (\S+) is false\./g, 'Một lần chạy $1 bước đi đến trạng thái mà $2 sai.'],
  [/Below, each step shows what it changed; the last one shows the state that breaks it\./g, 'Bên dưới, mỗi bước cho thấy nó đã đổi gì; bước cuối cho thấy trạng thái phá vỡ nó.'],
  [/(\S+) is not in this checkout, or cannot be read\./g, '$1 không có trong bản checkout này, hoặc không đọc được.'],
  [/Checking a model needs (.+?) on this computer, which could not be found\. Install (.+?), then try again\./g, 'Kiểm tra mô hình cần $1 trên máy này, nhưng không tìm thấy. Hãy cài $2 rồi thử lại.'],
  [/Checking uses Quint (\S+), downloaded from npm into Tayson's own data folder \(about 40 MB\), not into this repository\. Its install scripts are not run\./g, 'Việc kiểm tra dùng Quint $1, tải từ npm vào thư mục dữ liệu riêng của Tayson (khoảng 40 MB), không vào kho này. Các script cài đặt của nó không được chạy.'],
  [/The first check then downloads Quint's model checker \(about 190 MB\) from GitHub into \.quint in your home folder\./g, 'Lần kiểm tra đầu tiên sẽ tải bộ kiểm tra mô hình của Quint (khoảng 190 MB) từ GitHub vào .quint trong thư mục nhà của bạn.'],
  [/Nothing here uses AI\./g, 'Không phần nào ở đây dùng AI.'],
  [/Copy this request and paste it to an agent in a pane working in (.+?)\. Nothing is sent from here; sending it uses that account’s tokens\. What comes back is a draft until you check it\./g, 'Sao chép yêu cầu này và dán cho một tác tử trong khung đang làm việc ở $1. Không có gì được gửi từ đây; việc gửi sẽ dùng token của tài khoản đó. Kết quả trả về là bản nháp cho đến khi bạn kiểm tra.'],
  [/This records that you checked the diagrams against the code and they are right\. Tayson cannot check that for you\. It writes a line to (.+?) and will ask you to look again when the diagrams or the linked code change\./g, 'Thao tác này ghi nhận rằng bạn đã đối chiếu sơ đồ với mã và chúng đúng. Tayson không thể kiểm tra điều đó thay bạn. Nó ghi một dòng vào $1 và sẽ nhắc bạn xem lại khi sơ đồ hoặc mã liên kết thay đổi.'],
  [/(\d+) steps? name no code, so nothing will flag them later\./g, '$1 bước không gắn mã nào, nên sau này sẽ không có gì báo.'],
  [/A dot for each checkout that changed the module since leaving (.+?), committed or not\. Red ring: more than one\./g, 'Mỗi chấm là một bản checkout đã đổi module này kể từ khi tách khỏi $1, đã commit hay chưa. Vòng đỏ: nhiều hơn một.'],
  [/^Left out:/g, 'Bị bỏ qua:'],
  [/Commit (\w+) with uncommitted changes · code (\w+)\./g, 'Commit $1 có thay đổi chưa commit · mã $2.'],
  [/Commit (\w+) · code (\w+)\./g, 'Commit $1 · mã $2.'],
  [/A pass covers what the command checks, and no more\./g, 'Đạt chỉ bao gồm những gì lệnh kiểm tra, không hơn.'],
  [/It comes from (.+?), which is part of the repository, and it runs on this computer with your permissions:/g, 'Nó đến từ $1, là một phần của kho, và chạy trên máy này với quyền của bạn:'],
  [/Approve it only if you know what it does\. A changed command is asked about again\./g, 'Chỉ cho phép nếu bạn biết nó làm gì. Lệnh bị thay đổi sẽ được hỏi lại.'],
  [/A new session is made from “([^”]*)”\. This one is not changed\./g, 'Một phiên mới được tạo từ “$1”. Phiên này không bị thay đổi.'],
  [/Continue after: keeps this prompt and what came of it\./g, 'Tiếp tục sau: giữ prompt này và kết quả của nó.'],
  [/Ask it again: keeps only what came before, and copies the prompt for you to paste and change\./g, 'Hỏi lại: chỉ giữ phần trước đó, và sao chép prompt để bạn dán và sửa.'],
  [/Branching a Pi session has not been tried with Pi itself\./g, 'Rẽ nhánh phiên Pi chưa được thử với chính Pi.'],
  [/Only the conversation goes back\. Your files stay as they are now\./g, 'Chỉ hội thoại quay lại. Các tệp của bạn giữ nguyên như hiện tại.'],
];

/** Small phrases inside longer composed text, such as "1h ago · 2 panes". */
function viBits(text) {
  return text
    .replace(/\b(\d+) ?h ago\b/g, '$1 giờ trước').replace(/\b(\d+) ?m(?:in)? ago\b/g, '$1 phút trước').replace(/\b(\d+) ?d ago\b/g, '$1 ngày trước')
    .replace(/\bjust now\b/g, 'vừa xong').replace(/\b(\d+) panes?\b/g, '$1 khung');
}

/** The Vietnamese for `text` shown in `el`, or null when it is not the app's
 *  own words. */
function viOf(text, el) {
  const key = text.trim();
  if (!key || !/[A-Za-z]/.test(key)) return null;
  const pad = (s) => text.replace(key, s);
  if (Object.prototype.hasOwnProperty.call(VI, key)) return pad(VI[key]);
  for (const [pattern, to, scope] of VI_PATTERNS) {
    if (scope && !el?.closest(scope)) continue;
    if (pattern.test(key)) return pad(key.replace(pattern, to));
  }
  // Text in lines, such as a tooltip: each line on its own.
  if (key.includes('\n')) {
    const lines = text.split('\n').map((line) => viOf(line, el) ?? line);
    if (lines.join('\n') !== text) return lines.join('\n');
  }
  // Known phrases joined by " · ": only when every part is one, so a part
  // that is a name keeps the whole as it is.
  if (key.includes(' · ')) {
    const parts = key.split(' · ').map((part) => (Object.prototype.hasOwnProperty.call(VI, part) ? VI[part] : null));
    if (parts.every((part) => part !== null)) return pad(parts.join(' · '));
  }
  let out = text;
  for (const [pattern, to] of VI_SENTENCES) out = out.replace(pattern, to);
  return out === text ? null : out;
}

// Where people's own text is shown, never translated.
const KEEP = '.xterm, textarea, input, pre, code, svg, .diffwrap, .code, .vz-output, #ad-body, .blk, .msgs, .msg, [data-keep]';
const ATTRS = ['title', 'placeholder', 'aria-label'];
const englishOf = new WeakMap(); // text node -> its English
let uiLanguage = 'en';

/** Swaps the attribute's value for its Vietnamese, keeping the English. */
function translateAttr(el, attr) {
  if (el.closest(KEEP) && !el.matches('input, textarea')) return;
  const value = el.getAttribute(attr);
  const vi = value && viOf(value, el);
  if (vi && vi !== value) {
    el.setAttribute(`data-en-${attr}`, value);
    el.setAttribute(attr, vi);
  }
}

function translateNode(node) {
  if (node.nodeType === Node.TEXT_NODE) {
    const el = node.parentElement;
    if (!el || el.closest(KEEP)) return;
    const vi = viOf(node.data, el);
    if (vi !== null && vi !== node.data) {
      englishOf.set(node, node.data);
      node.data = vi;
    }
    return;
  }
  if (node.nodeType !== Node.ELEMENT_NODE) return;
  for (const el of [node, ...node.querySelectorAll('[title], [placeholder], [aria-label]')]) for (const attr of ATTRS) if (el.hasAttribute(attr)) translateAttr(el, attr);
  const walker = document.createTreeWalker(node, NodeFilter.SHOW_TEXT);
  for (let text = walker.nextNode(); text; text = walker.nextNode()) translateNode(text);
}

const translator = new MutationObserver((records) => {
  for (const r of records) {
    if (r.type === 'childList') r.addedNodes.forEach(translateNode);
    else if (r.type === 'characterData') translateNode(r.target);
    else if (r.type === 'attributes') translateAttr(r.target, r.attributeName);
  }
});

/** Shows the app in `lang`, now and for what is drawn from now on. */
function setLanguage(lang) {
  uiLanguage = LANGUAGES.some(([key]) => key === lang) ? lang : 'en';
  document.documentElement.lang = uiLanguage;
  translator.disconnect();
  if (uiLanguage === 'vi') {
    translateNode(document.body);
    translator.observe(document.body, { childList: true, subtree: true, characterData: true, attributes: true, attributeFilter: ATTRS });
    return;
  }
  // Back to English: what was swapped is swapped back.
  const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  for (let text = walker.nextNode(); text; text = walker.nextNode()) if (englishOf.has(text)) text.data = englishOf.get(text);
  for (const attr of ATTRS) {
    for (const el of document.querySelectorAll(`[data-en-${attr}]`)) {
      el.setAttribute(attr, el.getAttribute(`data-en-${attr}`));
      el.removeAttribute(`data-en-${attr}`);
    }
  }
}
