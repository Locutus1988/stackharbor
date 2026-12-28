cask "stackharbor" do
  version "1.2.0"
  sha256 "8251af8f133ec1b44c79620f6be8c413381c7319038933b4f5077192c359d82e"

  url "https://github.com/Locutus1988/stackharbor/releases/download/v#{version}/Stackharbor_#{version}_aarch64.dmg"
  name "Stackharbor"
  desc "Docker-Verwaltung in der macOS-Menüleiste"
  homepage "https://github.com/Locutus1988/stackharbor"

  depends_on arch: :arm64

  app "Stackharbor.app"

  postflight do
    system_command "/usr/bin/xattr",
                   args: ["-dr", "com.apple.quarantine", "#{appdir}/Stackharbor.app"]
  end

  zap trash: [
    "~/Library/Application Support/Stackharbor",
    "~/Library/Logs/Stackharbor",
  ]
end
