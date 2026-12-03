class OfficeMode < Formula
  desc "Pixel-art terminal office for your AI coding agents"
  homepage "https://github.com/Rossonerian/agent-office"
  version "1.4.0"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Rossonerian/agent-office/releases/download/v#{version}/office_mode-v#{version}-aarch64-apple-darwin.tar.gz"
      sha256 "faca35a1b07cd1ac7f471ae536106ed8232d4e3be0b9b7c8e89d25a62db2187b"
    end

    on_intel do
      url "https://github.com/Rossonerian/agent-office/releases/download/v#{version}/office_mode-v#{version}-x86_64-apple-darwin.tar.gz"
      sha256 "71aa0603b576301fd6bc000a2ee8493cb0297b4aa8bd78f4e5997f69d5168698"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/Rossonerian/agent-office/releases/download/v#{version}/office_mode-v#{version}-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "e1c62058d5c64f8bfb1b3da2efa1b72b50239a36654f720ef424f95c804d160d"
    end

    on_intel do
      url "https://github.com/Rossonerian/agent-office/releases/download/v#{version}/office_mode-v#{version}-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "b3c9125742fe663bf178795fee9ac51cbfb07ad02e7919c14cf2a2369a52e463"
    end
  end

  def install
    bin.install "office"
    bin.install "office-hook"
    bin.install "office-desktop" if File.exist?("office-desktop")
    bin.install_symlink "office" => "office_mode"
    (share/"office_mode").install "assets"
  end

  def caveats
    <<~EOS
      office_mode installs `office`, `office_mode`, `office-hook`, and `office-desktop` (`office desktop`).
      To wire Claude Code and Antigravity hooks automatically, run:
        office install-hooks
        office doctor
    EOS
  end

  test do
    assert_match "office #{version}", shell_output("#{bin}/office --version")
    assert_match "office #{version}", shell_output("#{bin}/office_mode --version")
    assert_match version.to_s, shell_output("#{bin}/office-desktop --version") if (bin/"office-desktop").exist?
    assert_match "themes", shell_output("#{bin}/office doctor")
  end
end
