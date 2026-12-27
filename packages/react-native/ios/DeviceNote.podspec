require 'json'

Pod::Spec.new do |s|
  s.name = 'DeviceNote'
  s.version = JSON.parse(File.read(File.join(__dir__, '..', 'package.json'))).fetch('version')
  s.summary = 'Expo bridge for the Genspark Note'
  s.homepage = 'https://github.com/hyperlapse122/genspark-note'
  s.license = { :type => 'MIT' }
  s.author = 'JPI Healthcare'
  s.source = { :git => 'https://github.com/hyperlapse122/genspark-note.git' }
  s.platform = :ios, '27.0'
  s.swift_version = '5.9'
  s.static_framework = true

  generated = File.join(__dir__, 'NoteSecrets.generated.swift')
  app_key = ENV.fetch('NOTE_APP_KEY', '')
  aes_key = ENV.fetch('NOTE_AUTH_AES_KEY_HEX', '')
  contents = <<~SWIFT
    enum ExpoNoteSecrets {
        static let appKey = String(decoding: [#{app_key.bytes.join(', ')}] as [UInt8], as: UTF8.self)
        static let aesKeyHex = String(decoding: [#{aes_key.bytes.join(', ')}] as [UInt8], as: UTF8.self)
    }
  SWIFT
  unless File.exist?(generated) && File.read(generated) == contents
    File.open(generated, File::WRONLY | File::CREAT | File::TRUNC, 0o600) { |file| file.write(contents) }
  end

  s.source_files = 'DeviceNoteModule.swift', 'CoreBluetoothTransport.swift',
                   'NoteCentral.swift', 'NoteWifi.swift', 'NoteSecrets.generated.swift'
  s.dependency 'ExpoModulesCore'
  s.dependency 'NoteKit', s.version.to_s
end
