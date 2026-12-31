cask "stackharbor" do
  version "1.8.1"
  sha256 "dc83c2659e6daa517226ebe2dccc814a4dca86d449d0916c64a587c6c87a4027"

  url "https://github.com/Locutus1988/stackharbor/releases/download/v#{version}/Stackharbor_#{version}_aarch64.dmg"
  name "Stackharbor"
  desc "Docker-Verwaltung in der macOS-Menüleiste"
  homepage "https://github.com/Locutus1988/stackharbor"

  depends_on arch: :arm64

  app "Stackharbor.app"

  zap trash: [
    "~/Library/Application Support/Stackharbor",
    "~/Library/Logs/Stackharbor",
  ]
end
